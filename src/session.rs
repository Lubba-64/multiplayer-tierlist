use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use time::OffsetDateTime;
use tokio::sync::RwLock;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UserSession {
    pub session_id: String,
    pub user_id: String,
    pub twitch_login: String,
    pub display_name: String,
    pub profile_image: Option<String>,
    pub created_at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    sessions: Arc<RwLock<HashMap<String, UserSession>>>,
}

impl SessionStore {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn create_session(
        &self,
        user_id: String,
        twitch_login: String,
        display_name: String,
        profile_image: Option<String>,
    ) -> String {
        let session_id = Uuid::new_v4().to_string();
        let now = OffsetDateTime::now_utc();
        let expires_at = now + time::Duration::hours(24);

        let session = UserSession {
            session_id: session_id.clone(),
            user_id,
            twitch_login,
            display_name,
            profile_image,
            created_at: now.unix_timestamp(),
            expires_at: expires_at.unix_timestamp(),
        };

        let mut sessions = self.sessions.write().await;
        sessions.insert(session_id.clone(), session);

        session_id
    }

    pub async fn get_session(&self, session_id: &str) -> Option<UserSession> {
        let sessions = self.sessions.read().await;
        sessions.get(session_id).cloned()
    }

    pub async fn get_sessions(&self) -> Vec<UserSession> {
        self.sessions
            .read()
            .await
            .values()
            .into_iter()
            .cloned()
            .collect()
    }

    pub async fn delete_session(&self, session_id: &str) {
        let mut sessions = self.sessions.write().await;
        sessions.remove(session_id);
    }
}
