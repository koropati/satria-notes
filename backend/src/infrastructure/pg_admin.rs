use async_trait::async_trait;
use sqlx::{PgPool, Postgres, QueryBuilder};
use time::OffsetDateTime;
use uuid::Uuid;

use super::pg_users::db_err;
use crate::domain::admin::{UserAdminRepository, UserCounts, UserFilter, UserSummary};
use crate::domain::{DomainError, Role, UserStatus};

pub struct PgUserAdminRepository(pub PgPool);

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: Uuid,
    email: String,
    name: String,
    role: String,
    status: String,
    created_at: OffsetDateTime,
    last_login_at: Option<OffsetDateTime>,
    storage_bytes: i64,
    activated: bool,
}

impl TryFrom<SummaryRow> for UserSummary {
    type Error = DomainError;
    fn try_from(r: SummaryRow) -> Result<Self, DomainError> {
        Ok(UserSummary {
            role: Role::parse(&r.role).ok_or_else(|| DomainError::internal("bad role"))?,
            status: UserStatus::parse(&r.status)
                .ok_or_else(|| DomainError::internal("bad status"))?,
            id: r.id,
            email: r.email,
            name: r.name,
            created_at: r.created_at,
            last_login_at: r.last_login_at,
            storage_bytes: r.storage_bytes,
            activated: r.activated,
        })
    }
}

const SELECT: &str = "SELECT u.id, u.email, u.name, u.role::text AS role, u.status::text AS status, \
    u.created_at, u.last_login_at, u.wrapped_key IS NOT NULL AS activated, \
    COALESCE((SELECT sum(m.size_bytes) FROM media m WHERE m.user_id = u.id), 0)::bigint AS storage_bytes \
    FROM users u WHERE TRUE";

/// `%`, `_` and `\` in user input are literal, not wildcards.
fn like_pattern(q: &str) -> String {
    let escaped = q
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

/// Locks every active admin and the target row, then checks the change keeps at least one
/// active admin. Concurrent demotions serialize on these row locks.
async fn guard_last_admin(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    id: Uuid,
    stays_active_admin: impl Fn(&str, &str) -> bool,
) -> Result<bool, DomainError> {
    let admins: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM users WHERE role = 'admin' AND status = 'active' ORDER BY id FOR UPDATE",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    let current: Option<(String, String)> =
        sqlx::query_as("SELECT role::text, status::text FROM users WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    let Some((role, status)) = current else {
        return Ok(false);
    };
    let is_active_admin = role == "admin" && status == "active";
    if is_active_admin && !stays_active_admin(&role, &status) && admins.len() <= 1 {
        return Err(DomainError::Conflict(
            "this is the last active admin; promote someone else first",
        ));
    }
    Ok(true)
}

#[async_trait]
impl UserAdminRepository for PgUserAdminRepository {
    async fn list(&self, f: &UserFilter) -> Result<Vec<UserSummary>, DomainError> {
        let mut b = QueryBuilder::<Postgres>::new(SELECT);
        if let Some(q) = &f.query {
            let p = like_pattern(q);
            b.push(" AND (u.email ILIKE ")
                .push_bind(p.clone())
                .push(" OR u.name ILIKE ")
                .push_bind(p)
                .push(")");
        }
        if let Some(role) = f.role {
            b.push(" AND u.role = ")
                .push_bind(role.as_str())
                .push("::user_role");
        }
        if let Some(status) = f.status {
            b.push(" AND u.status = ")
                .push_bind(status.as_str())
                .push("::user_status");
        }
        if let Some((created_at, id)) = f.after {
            b.push(" AND (u.created_at, u.id) < (")
                .push_bind(created_at)
                .push(", ")
                .push_bind(id)
                .push(")");
        }
        b.push(" ORDER BY u.created_at DESC, u.id DESC LIMIT ")
            .push_bind(f.limit);
        b.build_query_as::<SummaryRow>()
            .fetch_all(&self.0)
            .await
            .map_err(db_err)?
            .into_iter()
            .map(UserSummary::try_from)
            .collect()
    }

    async fn summary(&self, id: Uuid) -> Result<Option<UserSummary>, DomainError> {
        let mut b = QueryBuilder::<Postgres>::new(SELECT);
        b.push(" AND u.id = ").push_bind(id);
        b.build_query_as::<SummaryRow>()
            .fetch_optional(&self.0)
            .await
            .map_err(db_err)?
            .map(UserSummary::try_from)
            .transpose()
    }

    async fn update_guarded(
        &self,
        id: Uuid,
        role: Option<Role>,
        status: Option<UserStatus>,
    ) -> Result<bool, DomainError> {
        let mut tx = self.0.begin().await.map_err(db_err)?;
        let found = guard_last_admin(&mut tx, id, |cur_role, cur_status| {
            role.map_or(cur_role == "admin", |r| r == Role::Admin)
                && status.map_or(cur_status == "active", |s| s == UserStatus::Active)
        })
        .await?;
        if !found {
            return Ok(false);
        }
        sqlx::query(
            "UPDATE users SET role = COALESCE($2::user_role, role),
                    status = COALESCE($3::user_status, status), updated_at = now()
             WHERE id = $1",
        )
        .bind(id)
        .bind(role.map(Role::as_str))
        .bind(status.map(UserStatus::as_str))
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    async fn delete_guarded(&self, id: Uuid) -> Result<bool, DomainError> {
        let mut tx = self.0.begin().await.map_err(db_err)?;
        if !guard_last_admin(&mut tx, id, |_, _| false).await? {
            return Ok(false);
        }
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    async fn counts(&self) -> Result<UserCounts, DomainError> {
        let (total, active, suspended, admins, entries, storage_bytes): (
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = sqlx::query_as(
            "SELECT count(*),
                    count(*) FILTER (WHERE status = 'active'),
                    count(*) FILTER (WHERE status = 'suspended'),
                    count(*) FILTER (WHERE role = 'admin'),
                    (SELECT count(*) FROM entries),
                    COALESCE((SELECT sum(size_bytes) FROM media), 0)::bigint
             FROM users",
        )
        .fetch_one(&self.0)
        .await
        .map_err(db_err)?;
        Ok(UserCounts {
            total,
            active,
            suspended,
            admins,
            entries,
            storage_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::like_pattern;

    #[test]
    fn like_input_is_literal() {
        assert_eq!(like_pattern("a_b%c\\"), "%a\\_b\\%c\\\\%");
    }
}
