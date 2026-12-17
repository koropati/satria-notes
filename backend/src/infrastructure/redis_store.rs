//! Redis/Valkey adapter for sessions, reset tokens, replay markers and rate limits.
//! Only hashes of tokens are used as keys; no user content is stored here.
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use redis::aio::ConnectionManager;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::DomainError;
use crate::domain::auth::{RateLimiter, Session, SessionStore};
use crate::domain::entry::SearchCache;
use crate::domain::events::{Event, EventBus};

pub const REFRESH_TTL_SECS: u64 = 30 * 24 * 3600;
const RESET_TTL_SECS: u64 = 30 * 60;
pub const WS_TICKET_TTL_SECS: u64 = 30;
/// A rotated token replayed within this window is a lost race between tabs, not theft:
/// reject it without revoking the family (the other tab already set the new cookie).
const REUSE_GRACE_SECS: i64 = 10;

#[derive(Clone)]
pub struct RedisStore {
    con: ConnectionManager,
    prefix: String,
    access_ttl_secs: u64,
}

fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

fn redis_err(e: redis::RedisError) -> DomainError {
    DomainError::internal(e)
}

impl RedisStore {
    pub async fn connect(
        url: &str,
        prefix: impl Into<String>,
        access_ttl_secs: u64,
    ) -> Result<Self, redis::RedisError> {
        let con = redis::Client::open(url)?.get_connection_manager().await?;
        Ok(Self {
            con,
            prefix: prefix.into(),
            access_ttl_secs,
        })
    }

    fn key(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.prefix)
    }

    pub async fn ping(&self) -> Result<(), DomainError> {
        let mut con = self.con.clone();
        redis::cmd("PING")
            .query_async::<String>(&mut con)
            .await
            .map(|_| ())
            .map_err(redis_err)
    }

    /// Stores a refresh token for `session` and keeps the family and the user's family set alive.
    async fn put_refresh(&self, session: Session) -> Result<String, DomainError> {
        let token = new_token();
        let mut con = self.con.clone();
        redis::pipe()
            .atomic()
            .set_ex(
                self.key(&format!("rt:{}", digest(&token))),
                format!("{}:{}", session.user_id, session.family),
                REFRESH_TTL_SECS,
            )
            .ignore()
            .set_ex(
                self.key(&format!("fam:{}", session.family)),
                session.user_id.to_string(),
                REFRESH_TTL_SECS,
            )
            .ignore()
            .sadd(
                self.key(&format!("ufam:{}", session.user_id)),
                session.family.to_string(),
            )
            .ignore()
            .expire(
                self.key(&format!("ufam:{}", session.user_id)),
                REFRESH_TTL_SECS as i64,
            )
            .ignore()
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(token)
    }

    async fn revoke_family(&self, family: &str) -> Result<(), DomainError> {
        let mut con = self.con.clone();
        redis::cmd("DEL")
            .arg(self.key(&format!("fam:{family}")))
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)
    }
}

fn parse_session(v: &str) -> Option<Session> {
    let (user, family) = v.split_once(':')?;
    Some(Session {
        user_id: user.parse().ok()?,
        family: family.parse().ok()?,
    })
}

#[async_trait]
impl SessionStore for RedisStore {
    async fn create(&self, user_id: Uuid) -> Result<(Session, String), DomainError> {
        let session = Session {
            user_id,
            family: Uuid::now_v7(),
        };
        Ok((session, self.put_refresh(session).await?))
    }

    async fn rotate(&self, token: &str) -> Result<Option<(Session, String)>, DomainError> {
        let h = digest(token);
        let mut con = self.con.clone();
        // GETDEL makes rotation single-use even under concurrent requests.
        let current: Option<String> = redis::cmd("GETDEL")
            .arg(self.key(&format!("rt:{h}")))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;

        let Some(session) = current.as_deref().and_then(parse_session) else {
            let used: Option<String> = redis::cmd("GET")
                .arg(self.key(&format!("rtu:{h}")))
                .query_async(&mut con)
                .await
                .map_err(redis_err)?;
            if let Some((family, used_at)) = used.as_deref().and_then(|v| v.split_once(':'))
                && now() - used_at.parse::<i64>().unwrap_or(0) > REUSE_GRACE_SECS
            {
                tracing::warn!(%family, "refresh token reuse detected, revoking session family");
                self.revoke_family(family).await?;
            }
            return Ok(None);
        };

        let alive: bool = redis::cmd("EXISTS")
            .arg(self.key(&format!("fam:{}", session.family)))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        if !alive {
            return Ok(None);
        }
        redis::cmd("SET")
            .arg(self.key(&format!("rtu:{h}")))
            .arg(format!("{}:{}", session.family, now()))
            .arg("EX")
            .arg(REFRESH_TTL_SECS)
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(Some((session, self.put_refresh(session).await?)))
    }

    async fn revoke(&self, token: &str) -> Result<(), DomainError> {
        let mut con = self.con.clone();
        let current: Option<String> = redis::cmd("GETDEL")
            .arg(self.key(&format!("rt:{}", digest(token))))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        match current.as_deref().and_then(parse_session) {
            Some(s) => self.revoke_family(&s.family.to_string()).await,
            None => Ok(()),
        }
    }

    async fn revoke_all(&self, user_id: Uuid) -> Result<(), DomainError> {
        let mut con = self.con.clone();
        let set = self.key(&format!("ufam:{user_id}"));
        let families: Vec<String> = redis::cmd("SMEMBERS")
            .arg(&set)
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        let mut pipe = redis::pipe();
        pipe.atomic();
        for f in &families {
            pipe.del(self.key(&format!("fam:{f}"))).ignore();
        }
        pipe.del(set)
            .ignore()
            // Access tokens live at most access_ttl, so the marker can expire with them.
            .set_ex(
                self.key(&format!("authz:{user_id}")),
                now(),
                self.access_ttl_secs,
            )
            .ignore()
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)
    }

    async fn min_iat(&self, user_id: Uuid) -> Result<Option<i64>, DomainError> {
        let mut con = self.con.clone();
        redis::cmd("GET")
            .arg(self.key(&format!("authz:{user_id}")))
            .query_async(&mut con)
            .await
            .map_err(redis_err)
    }

    async fn issue_reset(&self, user_id: Uuid) -> Result<String, DomainError> {
        let token = new_token();
        let h = digest(&token);
        let mut con = self.con.clone();
        let slot = self.key(&format!("ureset:{user_id}"));
        let previous: Option<String> = redis::cmd("GETSET")
            .arg(&slot)
            .arg(&h)
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        let mut pipe = redis::pipe();
        pipe.atomic();
        if let Some(prev) = previous {
            pipe.del(self.key(&format!("reset:{prev}"))).ignore();
        }
        pipe.expire(&slot, RESET_TTL_SECS as i64)
            .ignore()
            .set_ex(
                self.key(&format!("reset:{h}")),
                user_id.to_string(),
                RESET_TTL_SECS,
            )
            .ignore()
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(token)
    }

    async fn consume_reset(&self, token: &str) -> Result<Option<Uuid>, DomainError> {
        let mut con = self.con.clone();
        let user: Option<String> = redis::cmd("GETDEL")
            .arg(self.key(&format!("reset:{}", digest(token))))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        let Some(user_id) = user.and_then(|u| u.parse::<Uuid>().ok()) else {
            return Ok(None);
        };
        redis::cmd("DEL")
            .arg(self.key(&format!("ureset:{user_id}")))
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(Some(user_id))
    }

    async fn peek_reset(&self, token: &str) -> Result<Option<Uuid>, DomainError> {
        let mut con = self.con.clone();
        let user: Option<String> = redis::cmd("GET")
            .arg(self.key(&format!("reset:{}", digest(token))))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(user.and_then(|u| u.parse().ok()))
    }

    async fn issue_ws_ticket(&self, user_id: Uuid) -> Result<String, DomainError> {
        let ticket = new_token();
        let mut con = self.con.clone();
        redis::cmd("SET")
            .arg(self.key(&format!("wst:{}", digest(&ticket))))
            .arg(user_id.to_string())
            .arg("EX")
            .arg(WS_TICKET_TTL_SECS)
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(ticket)
    }

    async fn consume_ws_ticket(&self, ticket: &str) -> Result<Option<Uuid>, DomainError> {
        let mut con = self.con.clone();
        let user: Option<String> = redis::cmd("GETDEL")
            .arg(self.key(&format!("wst:{}", digest(ticket))))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(user.and_then(|u| u.parse().ok()))
    }

    async fn claim_once(&self, key: &str, ttl_secs: u64) -> Result<bool, DomainError> {
        let mut con = self.con.clone();
        let set: Option<String> = redis::cmd("SET")
            .arg(self.key(&format!("once:{key}")))
            .arg(1)
            .arg("NX")
            .arg("EX")
            .arg(ttl_secs)
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(set.is_some())
    }
}

#[async_trait]
impl RateLimiter for RedisStore {
    /// Fixed window counter: one INCR per hit, key expires with its window.
    async fn hit(&self, key: &str, limit: u32, window_secs: u64) -> Result<(), DomainError> {
        let now = now() as u64;
        let window = now / window_secs;
        let mut con = self.con.clone();
        let k = self.key(&format!("rl:{key}:{window}"));
        let (count,): (u32,) = redis::pipe()
            .atomic()
            .incr(&k, 1)
            .expire(&k, window_secs as i64)
            .ignore()
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        if count > limit {
            return Err(DomainError::RateLimited {
                retry_after_secs: window_secs - now % window_secs,
            });
        }
        Ok(())
    }
}

const SEARCH_TTL_SECS: u64 = 5 * 60;

#[async_trait]
impl SearchCache for RedisStore {
    async fn get(&self, user_id: Uuid, key: &str) -> Result<Option<Vec<Uuid>>, DomainError> {
        let mut con = self.con.clone();
        let generation: Option<u64> = redis::cmd("GET")
            .arg(self.key(&format!("sgen:{user_id}")))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        let hit: Option<String> = redis::cmd("GET")
            .arg(self.key(&format!(
                "search:{user_id}:{}:{key}",
                generation.unwrap_or(0)
            )))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        Ok(hit.and_then(|ids| serde_json::from_str(&ids).ok()))
    }

    async fn put(&self, user_id: Uuid, key: &str, ids: &[Uuid]) -> Result<(), DomainError> {
        let mut con = self.con.clone();
        let generation: Option<u64> = redis::cmd("GET")
            .arg(self.key(&format!("sgen:{user_id}")))
            .query_async(&mut con)
            .await
            .map_err(redis_err)?;
        let value = serde_json::to_string(ids).map_err(DomainError::internal)?;
        redis::cmd("SET")
            .arg(self.key(&format!(
                "search:{user_id}:{}:{key}",
                generation.unwrap_or(0)
            )))
            .arg(value)
            .arg("EX")
            .arg(SEARCH_TTL_SECS)
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)
    }

    /// Bumping the generation orphans every cached result; they expire on their own TTL.
    async fn invalidate(&self, user_id: Uuid) -> Result<(), DomainError> {
        let mut con = self.con.clone();
        redis::cmd("INCR")
            .arg(self.key(&format!("sgen:{user_id}")))
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)
    }
}

#[async_trait]
impl EventBus for RedisStore {
    /// One channel per user; every instance's hub pattern-subscribes to `{prefix}events:*`.
    async fn publish(&self, user_id: Uuid, event: &Event) -> Result<(), DomainError> {
        let payload = serde_json::to_string(event).map_err(DomainError::internal)?;
        let mut con = self.con.clone();
        redis::cmd("PUBLISH")
            .arg(self.key(&format!("events:{user_id}")))
            .arg(payload)
            .query_async::<()>(&mut con)
            .await
            .map_err(redis_err)
    }
}
