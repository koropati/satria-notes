use async_trait::async_trait;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::auth::UserRepository;
use crate::domain::{DomainError, Role, User, UserStatus};

pub struct PgUserRepository(pub PgPool);

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    email: String,
    name: String,
    password_hash: String,
    role: String,
    status: String,
    key_salt: Vec<u8>,
    created_at: OffsetDateTime,
    last_login_at: Option<OffsetDateTime>,
}

impl TryFrom<Row> for User {
    type Error = DomainError;
    fn try_from(r: Row) -> Result<Self, DomainError> {
        Ok(User {
            role: Role::parse(&r.role).ok_or_else(|| DomainError::internal("bad role"))?,
            status: UserStatus::parse(&r.status)
                .ok_or_else(|| DomainError::internal("bad status"))?,
            id: r.id,
            email: r.email,
            name: r.name,
            password_hash: r.password_hash,
            key_salt: r.key_salt,
            created_at: r.created_at,
            last_login_at: r.last_login_at,
        })
    }
}

macro_rules! select_user {
    ($filter:literal) => {
        concat!(
            "SELECT id, email, name, password_hash, role::text AS role, status::text AS status, ",
            "key_salt, created_at, last_login_at FROM users WHERE ",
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
        let res = sqlx::query(
            "INSERT INTO users (id, email, name, password_hash, role, status, key_salt, created_at)
             VALUES ($1, $2, $3, $4, $5::user_role, $6::user_status, $7, $8)",
        )
        .bind(u.id)
        .bind(&u.email)
        .bind(&u.name)
        .bind(&u.password_hash)
        .bind(u.role.as_str())
        .bind(u.status.as_str())
        .bind(&u.key_salt)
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

    async fn set_password(&self, id: Uuid, password_hash: &str) -> Result<(), DomainError> {
        sqlx::query("UPDATE users SET password_hash = $2, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(password_hash)
            .execute(&self.0)
            .await
            .map_err(db_err)?;
        Ok(())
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

    async fn key_salt(&self, id: Uuid) -> Result<Option<Vec<u8>>, DomainError> {
        let row: Option<(Vec<u8>,)> = sqlx::query_as("SELECT key_salt FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.0)
            .await
            .map_err(db_err)?;
        Ok(row.map(|r| r.0))
    }
}
