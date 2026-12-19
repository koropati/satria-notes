use async_trait::async_trait;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::auth::UserRepository;
use crate::domain::{DomainError, KdfParams, Role, User, UserStatus, WrappedKeys};

pub struct PgUserRepository(pub PgPool);

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    email: String,
    name: String,
    password_hash: String,
    role: String,
    status: String,
    kdf_salt: Vec<u8>,
    kdf_m: i32,
    kdf_t: i32,
    kdf_p: i32,
    wrapped_key: Option<Vec<u8>>,
    recovery_wrapped_key: Option<Vec<u8>>,
    key_check: Option<Vec<u8>>,
    avatar_version: Option<i32>,
    created_at: OffsetDateTime,
    last_login_at: Option<OffsetDateTime>,
}

impl TryFrom<Row> for User {
    type Error = DomainError;
    fn try_from(r: Row) -> Result<Self, DomainError> {
        let keys = match (r.wrapped_key, r.recovery_wrapped_key, r.key_check) {
            (Some(wrapped_key), Some(recovery_wrapped_key), Some(key_check)) => Some(WrappedKeys {
                wrapped_key,
                recovery_wrapped_key,
                key_check,
            }),
            _ => None,
        };
        Ok(User {
            role: Role::parse(&r.role).ok_or_else(|| DomainError::internal("bad role"))?,
            status: UserStatus::parse(&r.status)
                .ok_or_else(|| DomainError::internal("bad status"))?,
            id: r.id,
            email: r.email,
            name: r.name,
            password_hash: r.password_hash,
            kdf: KdfParams {
                salt: r.kdf_salt,
                m: r.kdf_m,
                t: r.kdf_t,
                p: r.kdf_p,
            },
            keys,
            avatar_version: r.avatar_version,
            created_at: r.created_at,
            last_login_at: r.last_login_at,
        })
    }
}

macro_rules! select_user {
    ($filter:literal) => {
        concat!(
            "SELECT id, email, name, password_hash, role::text AS role, status::text AS status, ",
            "kdf_salt, kdf_m, kdf_t, kdf_p, wrapped_key, recovery_wrapped_key, key_check, ",
            "avatar_version, created_at, last_login_at FROM users WHERE ",
            $filter
        )
    };
}

pub(crate) fn db_err(e: sqlx::Error) -> DomainError {
    DomainError::internal(e)
}

#[async_trait]
impl UserRepository for PgUserRepository {
    async fn create(&self, u: &User) -> Result<(), DomainError> {
        let keys = u.keys.as_ref();
        let res = sqlx::query(
            "INSERT INTO users (id, email, name, password_hash, role, status, kdf_salt, kdf_m,
                                kdf_t, kdf_p, wrapped_key, recovery_wrapped_key, key_check,
                                created_at)
             VALUES ($1, $2, $3, $4, $5::user_role, $6::user_status, $7, $8, $9, $10, $11, $12,
                     $13, $14)",
        )
        .bind(u.id)
        .bind(&u.email)
        .bind(&u.name)
        .bind(&u.password_hash)
        .bind(u.role.as_str())
        .bind(u.status.as_str())
        .bind(&u.kdf.salt)
        .bind(u.kdf.m)
        .bind(u.kdf.t)
        .bind(u.kdf.p)
        .bind(keys.map(|k| &k.wrapped_key))
        .bind(keys.map(|k| &k.recovery_wrapped_key))
        .bind(keys.map(|k| &k.key_check))
        .bind(u.created_at)
        .execute(&self.0)
        .await;
        match res {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                Err(DomainError::Conflict("email already registered"))
            }
            Err(e) => Err(db_err(e)),
        }
    }

    async fn by_email(&self, email: &str) -> Result<Option<User>, DomainError> {
        sqlx::query_as::<_, Row>(select_user!("email = $1"))
            .bind(email)
            .fetch_optional(&self.0)
            .await
            .map_err(db_err)?
            .map(User::try_from)
            .transpose()
    }

    async fn by_id(&self, id: Uuid) -> Result<Option<User>, DomainError> {
        sqlx::query_as::<_, Row>(select_user!("id = $1"))
            .bind(id)
            .fetch_optional(&self.0)
            .await
            .map_err(db_err)?
            .map(User::try_from)
            .transpose()
    }

    async fn set_credentials(
        &self,
        id: Uuid,
        password_hash: &str,
        kdf: &KdfParams,
        keys: Option<&WrappedKeys>,
    ) -> Result<(), DomainError> {
        sqlx::query(
            "UPDATE users SET password_hash = $2, kdf_salt = $3, kdf_m = $4, kdf_t = $5,
                    kdf_p = $6,
                    wrapped_key = CASE WHEN $10 THEN $7 ELSE wrapped_key END,
                    recovery_wrapped_key = CASE WHEN $10 THEN $8 ELSE recovery_wrapped_key END,
                    key_check = CASE WHEN $10 THEN $9 ELSE key_check END,
                    updated_at = now()
             WHERE id = $1",
        )
        .bind(id)
        .bind(password_hash)
        .bind(&kdf.salt)
        .bind(kdf.m)
        .bind(kdf.t)
        .bind(kdf.p)
        .bind(keys.map(|k| &k.wrapped_key))
        .bind(keys.map(|k| &k.recovery_wrapped_key))
        .bind(keys.map(|k| &k.key_check))
        .bind(keys.is_some())
        .execute(&self.0)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn init_keys(&self, id: Uuid, keys: &WrappedKeys) -> Result<bool, DomainError> {
        let res = sqlx::query(
            "UPDATE users SET wrapped_key = $2, recovery_wrapped_key = $3, key_check = $4,
                    updated_at = now()
             WHERE id = $1 AND wrapped_key IS NULL",
        )
        .bind(id)
        .bind(&keys.wrapped_key)
        .bind(&keys.recovery_wrapped_key)
        .bind(&keys.key_check)
        .execute(&self.0)
        .await
        .map_err(db_err)?;
        Ok(res.rows_affected() == 1)
    }

    async fn wipe_content(&self, id: Uuid) -> Result<(), DomainError> {
        // Media rows and search tokens cascade from entries; files are removed by the media GC.
        let mut tx = self.0.begin().await.map_err(db_err)?;
        for sql in [
            "DELETE FROM entries WHERE user_id = $1",
            "DELETE FROM labels WHERE user_id = $1",
            "DELETE FROM media WHERE user_id = $1",
        ] {
            sqlx::query(sql)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    async fn update_profile(&self, id: Uuid, name: &str, email: &str) -> Result<(), DomainError> {
        let res =
            sqlx::query("UPDATE users SET name = $2, email = $3, updated_at = now() WHERE id = $1")
                .bind(id)
                .bind(name)
                .bind(email)
                .execute(&self.0)
                .await;
        match res {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                Err(DomainError::Conflict("email already registered"))
            }
            Err(e) => Err(db_err(e)),
        }
    }

    async fn set_avatar(&self, id: Uuid, present: bool) -> Result<Option<i32>, DomainError> {
        let (v,): (Option<i32>,) = sqlx::query_as(
            "UPDATE users SET avatar_version = CASE WHEN $2 THEN COALESCE(avatar_version, 0) + 1 END,
                    updated_at = now()
             WHERE id = $1 RETURNING avatar_version",
        )
        .bind(id)
        .bind(present)
        .fetch_one(&self.0)
        .await
        .map_err(db_err)?;
        Ok(v)
    }

    async fn touch_login(&self, id: Uuid) -> Result<(), DomainError> {
        sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
            .bind(id)
            .execute(&self.0)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn count(&self) -> Result<i64, DomainError> {
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users")
            .fetch_one(&self.0)
            .await
            .map_err(db_err)?;
        Ok(n)
    }
}
