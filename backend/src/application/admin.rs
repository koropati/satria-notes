use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Serialize;
use time::OffsetDateTime;
use uuid::Uuid;

use super::auth::AuthService;
use crate::domain::admin::{UserAdminRepository, UserCounts, UserFilter, UserSummary};
use crate::domain::auth::SessionStore;
use crate::domain::{DomainError, Role, UserStatus};

#[derive(Debug, Serialize)]
pub struct AdminUserDto {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub role: &'static str,
    pub status: &'static str,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_login_at: Option<OffsetDateTime>,
    pub storage_bytes: i64,
    pub activated: bool,
}

impl From<UserSummary> for AdminUserDto {
    fn from(u: UserSummary) -> Self {
        Self {
            id: u.id,
            email: u.email,
            name: u.name,
            role: u.role.as_str(),
            status: u.status.as_str(),
            created_at: u.created_at,
            last_login_at: u.last_login_at,
            storage_bytes: u.storage_bytes,
            activated: u.activated,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct UserPage {
    pub items: Vec<AdminUserDto>,
    pub next_cursor: Option<String>,
}

pub struct AdminService {
    pub users: Arc<dyn UserAdminRepository>,
    pub sessions: Arc<dyn SessionStore>,
    pub auth: Arc<AuthService>,
}

fn invalid(msg: &str) -> DomainError {
    DomainError::Validation(msg.into())
}

fn encode_cursor(created_at: OffsetDateTime, id: Uuid) -> String {
    URL_SAFE_NO_PAD.encode(format!("{}.{id}", created_at.unix_timestamp_nanos()))
}

fn decode_cursor(s: &str) -> Result<(OffsetDateTime, Uuid), DomainError> {
    let bad = || invalid("invalid cursor");
    let raw =
        String::from_utf8(URL_SAFE_NO_PAD.decode(s).map_err(|_| bad())?).map_err(|_| bad())?;
    let (t, id) = raw.split_once('.').ok_or_else(bad)?;
    Ok((
        OffsetDateTime::from_unix_timestamp_nanos(t.parse().map_err(|_| bad())?)
            .map_err(|_| bad())?,
        id.parse().map_err(|_| bad())?,
    ))
}

fn not_self(admin_id: Uuid, target: Uuid) -> Result<(), DomainError> {
    if admin_id == target {
        return Err(DomainError::Forbidden(
            "admins cannot change or delete their own account here",
        ));
    }
    Ok(())
}

impl AdminService {
    pub async fn list_users(
        &self,
        query: Option<String>,
        role: Option<Role>,
        status: Option<UserStatus>,
        cursor: Option<&str>,
        limit: Option<i64>,
    ) -> Result<UserPage, DomainError> {
        let query = query.map(|q| q.trim().to_owned()).filter(|q| !q.is_empty());
        if query.as_ref().is_some_and(|q| q.chars().count() > 100) {
            return Err(invalid("search is limited to 100 characters"));
        }
        let limit = limit.unwrap_or(25).clamp(1, 100);
        let mut rows = self
            .users
            .list(&UserFilter {
                query,
                role,
                status,
                after: cursor.map(decode_cursor).transpose()?,
                limit: limit + 1,
            })
            .await?;
        let next_cursor = if rows.len() as i64 > limit {
            rows.truncate(limit as usize);
            rows.last().map(|u| encode_cursor(u.created_at, u.id))
        } else {
            None
        };
        Ok(UserPage {
            items: rows.into_iter().map(Into::into).collect(),
            next_cursor,
        })
    }

    /// Role/status change. Any change kills the target's sessions (and open sockets) so the
    /// new role or suspension applies immediately rather than when the access token expires.
    pub async fn update_user(
        &self,
        admin_id: Uuid,
        id: Uuid,
        role: Option<Role>,
        status: Option<UserStatus>,
    ) -> Result<AdminUserDto, DomainError> {
        not_self(admin_id, id)?;
        if role.is_none() && status.is_none() {
            return Err(invalid("nothing to change: send role and/or status"));
        }
        if !self.users.update_guarded(id, role, status).await? {
            return Err(DomainError::NotFound);
        }
        self.sessions.revoke_all(id).await?;
        tracing::info!(%admin_id, user = %id, role = ?role, status = ?status, "admin updated user");
        self.users
            .summary(id)
            .await?
            .map(Into::into)
            .ok_or(DomainError::NotFound)
    }

    /// Creates the account and returns it with its activation link (also emailed), so the
    /// admin can hand it over directly when email is not configured.
    pub async fn invite(
        &self,
        admin_id: Uuid,
        name: &str,
        email: &str,
        role: Role,
    ) -> Result<(AdminUserDto, String), DomainError> {
        let (user, link) = self.auth.invite(name, email, role).await?;
        tracing::info!(%admin_id, user = %user.id, role = role.as_str(), "admin invited user");
        let dto = self
            .users
            .summary(user.id)
            .await?
            .map(Into::into)
            .ok_or(DomainError::NotFound)?;
        Ok((dto, link))
    }

    pub async fn trigger_reset(&self, admin_id: Uuid, id: Uuid) -> Result<(), DomainError> {
        let user = self
            .auth
            .users
            .by_id(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if user.status != UserStatus::Active {
            return Err(invalid("activate the account before sending a reset link"));
        }
        self.auth.send_reset(&user).await?;
        tracing::info!(%admin_id, user = %id, "admin sent password reset");
        Ok(())
    }

    /// Deletes the account and everything in it (entries, labels, media rows by cascade; files
    /// by the media GC). Irreversible.
    pub async fn delete_user(&self, admin_id: Uuid, id: Uuid) -> Result<(), DomainError> {
        not_self(admin_id, id)?;
        if !self.users.delete_guarded(id).await? {
            return Err(DomainError::NotFound);
        }
        self.sessions.revoke_all(id).await?;
        tracing::warn!(%admin_id, user = %id, "admin deleted user");
        Ok(())
    }

    pub async fn counts(&self) -> Result<UserCounts, DomainError> {
        self.users.counts().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trip() {
        let at = OffsetDateTime::from_unix_timestamp_nanos(1_797_000_000_000_000_123).unwrap();
        let id = Uuid::now_v7();
        assert_eq!(decode_cursor(&encode_cursor(at, id)).unwrap(), (at, id));
        assert!(decode_cursor("nope").is_err());
    }

    #[test]
    fn admins_cannot_target_themselves() {
        let me = Uuid::now_v7();
        assert!(matches!(not_self(me, me), Err(DomainError::Forbidden(_))));
        assert!(not_self(me, Uuid::now_v7()).is_ok());
    }
}
