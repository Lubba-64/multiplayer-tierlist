mod auth;
mod images;
mod session;
mod templates;
mod tierlist;
mod twitch;
use askama::Template;
use axum::{
    extract::{Host, Query, State},
    handler::HandlerWithoutStateExt,
    http::{uri::Authority, HeaderMap, StatusCode, Uri},
    response::{Html, Redirect, Response},
    routing::{get, post},
    Form, Json, Router,
};
use axum_server::tls_rustls::RustlsConfig;
use dotenv::dotenv;
use serde::Deserialize;
use std::net::SocketAddr;
use std::{env, path::PathBuf};
use tower_http::{services::ServeDir, BoxError};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
use uuid::Uuid;

use crate::{
    auth::AuthService,
    images::{delete_image, upload_image, ImageStore},
    session::UserSession,
    templates::{Admin, AdminLogin, IndexTemplate, LoginTemplate},
    tierlist::TierlistStore,
};

#[derive(Clone)]
pub struct AppState {
    pub auth_service: AuthService,
    pub image_store: ImageStore,
    pub tierlist_store: TierlistStore,
}

impl axum::extract::FromRef<AppState> for AuthService {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.auth_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for TierlistStore {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.tierlist_store.clone()
    }
}

impl axum::extract::FromRef<AppState> for ImageStore {
    fn from_ref(app_state: &AppState) -> Self {
        app_state.image_store.clone()
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
struct Ports {
    http: u16,
    https: u16,
}

#[allow(dead_code)]
async fn redirect_http_to_https(ports: Ports, addr: SocketAddr) {
    fn make_https(host: &str, uri: Uri, https_port: u16) -> Result<Uri, BoxError> {
        let mut parts = uri.into_parts();
        parts.scheme = Some(axum::http::uri::Scheme::HTTPS);
        if parts.path_and_query.is_none() {
            parts.path_and_query = Some("/".parse().unwrap());
        }
        let authority: Authority = host.parse()?;
        let bare_host = match authority.port() {
            Some(port_struct) => authority
                .as_str()
                .strip_suffix(port_struct.as_str())
                .unwrap()
                .strip_suffix(':')
                .unwrap(),
            None => authority.as_str(),
        };
        parts.authority = Some(format!("{bare_host}:{https_port}").parse()?);
        Ok(Uri::from_parts(parts)?)
    }
    let redirect = move |Host(host): Host, uri: Uri| async move {
        match make_https(&host, uri, ports.https) {
            Ok(uri) => Ok(Redirect::permanent(&uri.to_string())),
            Err(error) => {
                tracing::warn!(%error, "failed to convert URI to HTTPS");
                Err(StatusCode::BAD_REQUEST)
            }
        }
    };
    let addr = SocketAddr::from((addr.ip(), ports.http));
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    tracing::debug!("listening on {}", listener.local_addr().unwrap());
    axum::serve(listener, redirect.into_make_service())
        .await
        .unwrap();
}

#[tokio::main]
async fn main() {
    dotenv().expect("expected dotenv");
    let ports;
    let listener;
    if env::var("PRODUCTION").unwrap_or("".to_string()) == "" {
        ports = Ports {
            http: 8080,
            https: 8443,
        };
        listener = SocketAddr::from(([0, 0, 0, 0], ports.https));
    } else {
        ports = Ports {
            http: 80,
            https: 443,
        };
        listener = SocketAddr::from(([0, 0, 0, 0], ports.https));
    }

    let auth_service = AuthService::new(
        std::env::var("TWITCH_CLIENT_ID").expect("TWITCH_CLIENT_ID must be set"),
        std::env::var("TWITCH_CLIENT_SECRET").expect("TWITCH_CLIENT_SECRET must be set"),
        "https://localhost:8443/auth/callback".to_string(),
    );

    let mut image_store = ImageStore::new("./uploads".to_string());

    match image_store.load_existing_images().await {
        Err(x) => {
            println!("{:#?}", x);
        }
        _ => {}
    }

    let tierlist_store = TierlistStore::new();

    let app_state = AppState {
        image_store,
        auth_service,
        tierlist_store,
    };

    let app = Router::new()
        .route("/", get(index))
        .route("/login", get(login_page))
        .route("/auth/callback", get(auth_callback))
        .route("/logout", post(logout))
        .route("/admin", get(admin_panel))
        .route("/admin/login", get(admin_login))
        .route("/admin/login", post(handle_admin_login))
        .route("/admin/logout", get(handle_admin_logout))
        .route("/admin/tierlist/config", post(admin_tierlist_config))
        .route("/images/upload", post(upload_image))
        .route("/delete_images/:filename", post(delete_image))
        .route("/tierlist/rank", post(set_tierlist_rank))
        .route(
            "/admin/ranking-status/increment",
            post(increment_ranking_status),
        )
        .nest_service("/public", ServeDir::new("public"))
        .nest_service("/uploads", ServeDir::new("uploads"))
        .with_state(app_state);

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| format!("{}=debug", env!("CARGO_CRATE_NAME")).into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    tokio::spawn(redirect_http_to_https(ports, listener));

    let config = RustlsConfig::from_pem_file(
        PathBuf::from("./").join("private").join("cert.pem"),
        PathBuf::from("./").join("private").join("key.pem"),
    )
    .await
    .unwrap();

    tracing::debug!("listening on {}", listener);
    axum_server::bind_rustls(listener, config)
        .serve(app.into_make_service())
        .await
        .unwrap();
}

#[derive(Deserialize)]
pub struct TierlistRankSet {
    filename: String,
    tier: Option<String>,
}

pub async fn set_tierlist_rank(
    State(tierlist_store): State<TierlistStore>,
    State(auth_service): State<AuthService>,
    headers: HeaderMap,
    Json(data): Json<TierlistRankSet>,
) {
    let (user, _is_admin) = get_user(&auth_service, &headers).await;
    tierlist_store.change_rank(data, user).await;
}

#[derive(Deserialize)]
pub struct TierlistConfigData {
    pub tiers: Vec<(String, String)>,
}

#[axum::debug_handler(state=AppState)]
pub async fn admin_tierlist_config(
    State(mut tierlist_store): State<TierlistStore>,
    State(auth_service): State<AuthService>,
    State(image_store): State<ImageStore>,
    Json(data): Json<TierlistConfigData>,
) -> Result<Response, Html<String>> {
    {
        let mut config = tierlist_store.config.write().await;
        (*config).0 = data.tiers.clone();
        config
            .save()
            .map_err(|e| format!("Failed to save config: {}", e))?;
    }
    tierlist_store
        .init_tierlists(&auth_service.session_store, &image_store)
        .await;

    let response = Response::builder()
        .status(StatusCode::OK)
        .body(axum::body::Body::empty())
        .map_err(|e| format!("Failed to build response: {}", e))?;
    Ok(response)
}

pub async fn increment_ranking_status(
    State(mut tierlist_store): State<TierlistStore>,
    State(auth_service): State<AuthService>,
    State(image_store): State<ImageStore>,
) -> Result<Response, Html<String>> {
    let current_status = tierlist_store.ranking_status.read().await.clone();
    tierlist_store.ranking_status.write().await.increment();

    // Only reinitialize tierlists when transitioning from Unset to Ranking
    if current_status.is_unset() {
        tierlist_store
            .init_tierlists(&auth_service.session_store, &image_store)
            .await;
    } else if current_status.is_ranking() {
        // When transitioning from Ranking to Finished, compute and cache the aggregated rankings
        tierlist_store.compute_and_cache_aggregated_rankings().await;
    } else if current_status.is_finished() {
        // When transitioning from Finished back to Unset, clear the cache
        tierlist_store.clear_aggregated_cache().await;
    }

    let response = Response::builder()
        .status(StatusCode::OK)
        .body(axum::body::Body::empty())
        .map_err(|e| format!("Failed to build response: {}", e))?;
    Ok(response)
}

fn extract_cookie_from_headers<'a>(
    headers: &'a HeaderMap,
    cookie_name: &'a str,
) -> Option<&'a str> {
    let cookie_headers = headers.get_all(axum::http::header::COOKIE);
    for cookie_header in cookie_headers.iter() {
        let cookies = cookie_header.to_str().ok()?;

        for cookie in cookies.split(';') {
            let cookie = cookie.trim();
            if cookie.starts_with(format!("{}=", cookie_name).as_str()) {
                return cookie
                    .trim_start_matches(format!("{}=", cookie_name).as_str())
                    .split(';')
                    .next();
            }
        }
    }

    None
}

fn extract_session_id_from_headers(headers: &HeaderMap) -> Option<&str> {
    extract_cookie_from_headers(headers, "session_id")
}

fn extract_admin_token_from_headers(headers: &HeaderMap) -> Option<&str> {
    extract_cookie_from_headers(headers, "admin_token")
}

async fn get_user(auth_service: &AuthService, headers: &HeaderMap) -> (Option<UserSession>, bool) {
    let session_id = extract_session_id_from_headers(&headers);
    match session_id {
        Some(x) => match auth_service.session_store.get_session(x).await {
            Some(y) => {
                let admin_password =
                    std::env::var("ADMIN_PASSWORD").unwrap_or_else(|_| "admin123".to_string());
                let cookie = extract_admin_token_from_headers(headers);
                return (
                    Some(y),
                    match cookie {
                        Some(cookie) => cookie == admin_password,
                        None => false,
                    },
                );
            }
            None => {}
        },
        None => {}
    }
    return (None, false);
}

async fn index(
    State(auth_service): State<AuthService>,
    State(tierlist_store): State<TierlistStore>,
    headers: HeaderMap,
) -> Html<String> {
    let (user, is_admin) = get_user(&auth_service, &headers).await;
    let ranking_status = tierlist_store.ranking_status.read().await.clone();
    let tierlist = if ranking_status.is_finished() {
        tierlist_store.get_aggregated_rankings().await
    } else {
        tierlist_store.get_tierlist(user.clone()).await
    };
    let template = IndexTemplate {
        is_admin,
        ranking_status,
        tierlist_config: tierlist_store.config.read().await.clone(),
        tierlist,
        user,
    };
    Html(template.render().unwrap())
}

async fn admin_login(
    State(auth_service): State<AuthService>,
    headers: HeaderMap,
) -> Result<Redirect, Html<String>> {
    let (user, is_admin) = get_user(&auth_service, &headers).await;
    if is_admin {
        Ok(Redirect::to("/admin"))
    } else {
        Err(Html(
            AdminLogin {
                is_admin,
                user: user,
                error: None,
            }
            .render()
            .unwrap(),
        ))
    }
}

async fn login_page(State(auth_service): State<AuthService>) -> Html<String> {
    let state = Uuid::new_v4().to_string();
    let auth_url = auth_service.get_auth_url(&state);
    let template = LoginTemplate { auth_url };
    Html(template.render().unwrap())
}

#[derive(Debug, Deserialize)]
struct AuthCallback {
    code: Option<String>,
    error: Option<String>,
}

#[axum::debug_handler]
async fn auth_callback(
    State(state): State<AppState>,
    Query(query): Query<AuthCallback>,
) -> Result<Response, Html<String>> {
    let auth_service = &state.auth_service;
    let tierlist_store = &state.tierlist_store;
    let image_store = &state.image_store;

    // Check for OAuth errors first
    if let Some(error) = &query.error {
        let error_desc = query.code.as_deref().unwrap_or("no description");
        return Err(Html(format!("OAuth error: {} - {}", error, error_desc)));
    }

    // Check if we have a code
    let code = query
        .code
        .as_ref()
        .ok_or("No authorization code received")
        .map_err(|x| Html(x.to_string()))?;

    let token_response = auth_service
        .exchange_code_for_token(code)
        .await
        .map_err(|e| format!("Token exchange failed: {}", e))?;

    let twitch_user = auth_service
        .get_twitch_user(&token_response.access_token)
        .await
        .map_err(|e| format!("Failed to get user info: {}", e))?;

    let session_id = auth_service
        .session_store
        .create_session(
            twitch_user.id.clone(),
            twitch_user.login.clone(),
            twitch_user.display_name.clone(),
            twitch_user.profile_image_url.clone(),
        )
        .await;

    // Get the created session and initialize tierlist for new user
    if let Some(user_session) = auth_service.session_store.get_session(&session_id).await {
        tierlist_store
            .init_user_tierlist(user_session, image_store)
            .await;
    }

    let cookie_value = format!(
        "session_id={}; Path=/; Max-Age=86400; Secure; HttpOnly",
        session_id
    );

    let mut headers = HeaderMap::new();

    headers.insert(
        axum::http::header::SET_COOKIE,
        cookie_value.parse().unwrap(),
    );

    let response = Response::builder()
        .status(StatusCode::SEE_OTHER)
        .header(axum::http::header::LOCATION, "/")
        .header(
            axum::http::header::SET_COOKIE,
            format!(
                "session_id={}; Path=/; Max-Age=86400; Secure; HttpOnly",
                session_id
            ),
        )
        .body(axum::body::Body::empty())
        .map_err(|e| format!("Failed to build response: {}", e))?;

    println!("✅ Session created and cookie set");
    Ok(response)
}

async fn logout(
    State(auth_service): State<AuthService>,
    headers: HeaderMap,
) -> (HeaderMap, Redirect) {
    let (user, _is_admin) = get_user(&auth_service, &headers).await;
    match user {
        Some(x) => {
            auth_service
                .session_store
                .delete_session(&x.session_id)
                .await;
        }
        _ => {}
    }
    let cookie_value = "session_id=; Path=/; Max-Age=86400; Secure; HttpOnly".to_string();
    let mut headers = HeaderMap::new();
    headers.insert("set-cookie", cookie_value.parse().unwrap());
    (headers, Redirect::to("/"))
}

#[derive(serde::Deserialize)]
pub struct AdminLoginForm {
    pub password: String,
}

pub async fn admin_panel(
    State(auth_service): State<AuthService>,
    State(image_store): State<ImageStore>,
    State(tierlist_store): State<TierlistStore>,
    headers: HeaderMap,
) -> Result<Html<String>, Html<String>> {
    let (user, is_admin) = get_user(&auth_service, &headers).await;
    if !is_admin {
        let template = AdminLogin {
            user: user,
            error: Some("Invalid admin password".to_string()),
            is_admin,
        };
        Err(Html(template.render().unwrap()))
    } else {
        Ok(Html(
            Admin {
                user: user,
                is_admin,
                tierlist_config: tierlist_store.config.read().await.clone(),
                images: image_store.get_images().await,
                ranking_status: tierlist_store.ranking_status.read().await.clone(),
            }
            .render()
            .unwrap(),
        ))
    }
}

async fn handle_admin_logout() -> (HeaderMap, Redirect) {
    let cookie_value = "admin_token=; Path=/; Max-Age=86400; Secure; HttpOnly".to_string();
    let mut headers = HeaderMap::new();
    headers.insert("set-cookie", cookie_value.parse().unwrap());
    (headers, Redirect::to("/"))
}

pub async fn handle_admin_login(
    State(auth_service): State<AuthService>,
    headers: HeaderMap,
    Form(form): Form<AdminLoginForm>,
) -> Result<(HeaderMap, Redirect), Html<String>> {
    let (user, is_admin) = get_user(&auth_service, &headers).await;
    let admin_password = std::env::var("ADMIN_PASSWORD").unwrap_or_else(|_| "admin123".to_string());
    if form.password == admin_password {
        let cookie_value = format!(
            "admin_token={}; Path=/; Max-Age=86400; Secure; HttpOnly",
            admin_password
        );
        let mut headers = HeaderMap::new();
        headers.insert("set-cookie", cookie_value.parse().unwrap());
        Ok((headers, Redirect::to("/admin")))
    } else {
        let template = AdminLogin {
            error: match user {
                Some(_) => Some("Invalid admin password".to_string()),
                _ => Some("Not logged into twitch".to_string()),
            },
            user: user,
            is_admin,
        };
        Err(Html(template.render().unwrap()))
    }
}
