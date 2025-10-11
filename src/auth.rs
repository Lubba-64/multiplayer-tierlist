use crate::session::SessionStore;
use crate::twitch::{TokenResponse, TwitchOAuthConfig, TwitchUser};
use anyhow::anyhow;
use reqwest::Client;

#[derive(Clone)]
pub struct AuthService {
    pub twitch_config: TwitchOAuthConfig,
    pub session_store: SessionStore,
    pub http_client: Client,
}

impl AuthService {
    pub fn new(client_id: String, client_secret: String, redirect_uri: String) -> Self {
        Self {
            twitch_config: TwitchOAuthConfig::new(client_id, client_secret, redirect_uri),
            session_store: SessionStore::new(),
            http_client: Client::new(),
        }
    }

    pub fn get_auth_url(&self, state: &str) -> String {
        format!(
            "{}?client_id={}&redirect_uri={}&response_type=code&scope=user:read:email&state={}",
            self.twitch_config.auth_url,
            self.twitch_config.client_id,
            urlencoding::encode(&self.twitch_config.redirect_uri),
            state
        )
    }

    pub async fn exchange_code_for_token(
        &self,
        code: &str,
    ) -> Result<TokenResponse, anyhow::Error> {
        let params = [
            ("client_id", self.twitch_config.client_id.as_str()),
            ("client_secret", self.twitch_config.client_secret.as_str()),
            ("code", code),
            ("grant_type", "authorization_code"),
            ("redirect_uri", &self.twitch_config.redirect_uri),
        ];
        let response = match self
            .http_client
            .post(&self.twitch_config.token_url)
            .form(&params)
            .send()
            .await
            .map_err(|e| format!("Request failed: {}", e))
        {
            Err(_x) => return Err(anyhow!("fuck")),
            Ok(x) => x,
        };

        let response_bytes = match response
            .bytes()
            .await
            .map_err(|e| format!("Failed to read response bytes: {}", e))
        {
            Err(_x) => return Err(anyhow!("fuck")),
            Ok(x) => x,
        };

        match serde_json::from_slice::<TokenResponse>(&response_bytes) {
            Ok(token_response) => Ok(token_response),
            Err(_e) => Err(anyhow!("failed to parse tok resp")),
        }
    }

    pub async fn get_twitch_user(&self, access_token: &str) -> Result<TwitchUser, reqwest::Error> {
        let response = self
            .http_client
            .get("https://api.twitch.tv/helix/users")
            .header("Authorization", format!("Bearer {}", access_token))
            .header("Client-Id", &self.twitch_config.client_id)
            .send()
            .await?
            .json::<serde_json::Value>()
            .await?;

        let user_data = &response["data"][0];
        Ok(TwitchUser {
            id: user_data["id"].as_str().unwrap_or_default().to_string(),
            login: user_data["login"].as_str().unwrap_or_default().to_string(),
            display_name: user_data["display_name"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            profile_image_url: user_data["profile_image_url"]
                .as_str()
                .map(|s| s.to_string()),
        })
    }
}
