use askama::Template;

use crate::{
    images::UploadedImage,
    session::UserSession,
    tierlist::{RankingStatus, Tierlist, TierlistConfig},
};

#[derive(Template)]
#[template(path = "index.html")]
pub struct IndexTemplate {
    pub is_admin: bool,
    pub user: Option<UserSession>,
    pub ranking_status: RankingStatus,
    pub tierlist_config: TierlistConfig,
    pub tierlist: Tierlist,
}

#[derive(Template)]
#[template(path = "login.html")]
pub struct LoginTemplate {
    pub auth_url: String,
}

#[derive(Template)]
#[template(path = "admin_login.html")]
pub struct AdminLogin {
    pub error: Option<String>,
    pub is_admin: bool,
    pub user: Option<UserSession>,
}

#[derive(Template)]
#[template(path = "admin.html")]
pub struct Admin {
    pub is_admin: bool,
    pub user: Option<UserSession>,
    pub images: Vec<UploadedImage>,
    pub tierlist_config: TierlistConfig,
    pub ranking_status: RankingStatus,
}
