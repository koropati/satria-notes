use async_trait::async_trait;
use sqlx::PgPool;
use uuid::Uuid;

use super::pg_users::db_err;
use crate::domain::DomainError;
use crate::domain::push::{PushSubscription, PushSubscriptions};

pub struct PgPushSubscriptions(pub PgPool);

#[async_trait]
impl PushSubscriptions for PgPushSubscriptions {
    async fn save(&self, s: &PushSubscription, keep: i64) -> Result<(), DomainError> {
        let mut tx = self.0.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO push_subscriptions (endpoint, user_id, p256dh, auth) VALUES ($1, $2, $3, $4)
             ON CONFLICT (endpoint) DO UPDATE
             SET user_id = $2, p256dh = $3, auth = $4, created_at = now()",
        )
        .bind(&s.endpoint)
        .bind(s.user_id)
        .bind(&s.p256dh)
        .bind(&s.auth)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "DELETE FROM push_subscriptions WHERE user_id = $1 AND endpoint NOT IN
               (SELECT endpoint FROM push_subscriptions WHERE user_id = $1
                ORDER BY created_at DESC LIMIT $2)",
        )
        .bind(s.user_id)
        .bind(keep)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)
    }

    async fn remove(&self, user_id: Uuid, endpoint: &str) -> Result<(), DomainError> {
        sqlx::query("DELETE FROM push_subscriptions WHERE user_id = $1 AND endpoint = $2")
            .bind(user_id)
            .bind(endpoint)
            .execute(&self.0)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn for_user(&self, user_id: Uuid) -> Result<Vec<PushSubscription>, DomainError> {
        let rows: Vec<(String, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT endpoint, p256dh, auth FROM push_subscriptions WHERE user_id = $1",
        )
        .bind(user_id)
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(endpoint, p256dh, auth)| PushSubscription {
                endpoint,
                user_id,
                p256dh,
                auth,
            })
            .collect())
    }

    async fn forget(&self, endpoint: &str) -> Result<(), DomainError> {
        sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = $1")
            .bind(endpoint)
            .execute(&self.0)
            .await
            .map_err(db_err)?;
        Ok(())
    }
}
