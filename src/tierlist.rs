use std::{collections::HashMap, sync::Arc};

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::{
    images::{ImageStore, UploadedImage},
    session::{SessionStore, UserSession},
    TierlistRankSet,
};

#[derive(Serialize, Deserialize, Clone)]
pub struct TierlistConfig(pub Vec<(String, String)>);

impl Default for TierlistConfig {
    fn default() -> Self {
        TierlistConfig(vec![
            ("S".to_string(), "#FF7F7E".to_string()),
            ("A".to_string(), "#FFBF7F".to_string()),
            ("B".to_string(), "#FFDF80".to_string()),
            ("C".to_string(), "#FEFF7F".to_string()),
            ("D".to_string(), "#BEFF7F".to_string()),
            ("F".to_string(), "#7EFF80".to_string()),
        ])
    }
}

impl TierlistConfig {
    pub fn new() -> TierlistConfig {
        let mut self_ = Self(vec![]);
        match self_.load() {
            Ok(_x) => {}
            Err(_x) => return TierlistConfig::default(),
        }
        return self_;
    }

    pub fn save(&self) -> Result<(), Box<dyn std::error::Error>> {
        std::fs::write("./tierlist-config.ron", ron::ser::to_string(&self)?)?;
        Ok(())
    }

    pub fn load(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        *self = ron::de::from_str(&std::fs::read_to_string("./tierlist-config.ron")?)?;
        Ok(())
    }
}

#[derive(Default, Clone, Debug)]
pub struct Tierlist {
    pub user: UserSession,
    pub rankings: HashMap<String, Vec<UploadedImage>>,
    pub unranked: Vec<UploadedImage>,
}

impl Tierlist {
    pub fn get_rankings(&self, name: String) -> Vec<UploadedImage> {
        self.rankings.get(&name).unwrap_or(&Vec::new()).clone()
    }

    pub fn remove_image(&mut self, filename: String) {
        match self
            .unranked
            .iter()
            .map(|x| x.filename.clone())
            .collect::<Vec<_>>()
            .iter()
            .position(|x| *x == filename)
        {
            Some(x) => {
                self.unranked.remove(x);
                return;
            }
            None => {}
        }
        for (_tier_name, tier_items) in self.rankings.iter_mut() {
            match tier_items
                .iter()
                .map(|x| x.filename.clone())
                .collect::<Vec<_>>()
                .iter()
                .position(|x| *x == filename)
            {
                Some(x) => {
                    tier_items.remove(x);
                    return;
                }
                None => {}
            }
        }
    }
}

#[derive(Clone)]
pub struct TierlistStore {
    pub config: Arc<RwLock<TierlistConfig>>,
    tierlists: Arc<RwLock<Vec<Arc<RwLock<Tierlist>>>>>,
    pub ranking_status: Arc<RwLock<RankingStatus>>,
    aggregated_tierlist: Arc<RwLock<Option<Tierlist>>>,
}

#[derive(Clone)]
pub enum RankingStatus {
    Unset,
    Ranking,
    Finished,
}

impl RankingStatus {
    pub fn is_unset(&self) -> bool {
        return match self {
            RankingStatus::Unset => true,
            _ => false,
        };
    }
    pub fn is_ranking(&self) -> bool {
        return match self {
            RankingStatus::Ranking => true,
            _ => false,
        };
    }
    pub fn is_finished(&self) -> bool {
        return match self {
            RankingStatus::Finished => true,
            _ => false,
        };
    }

    pub fn increment(&mut self) {
        *self = match *self {
            RankingStatus::Unset => RankingStatus::Ranking,
            RankingStatus::Ranking => RankingStatus::Finished,
            RankingStatus::Finished => RankingStatus::Unset,
        }
    }
}

impl TierlistStore {
    pub fn new() -> Self {
        Self {
            config: Arc::new(RwLock::new(TierlistConfig::new())),
            tierlists: Arc::new(RwLock::new(vec![])),
            ranking_status: Arc::new(RwLock::new(RankingStatus::Unset)),
            aggregated_tierlist: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn init_tierlists(&mut self, session_store: &SessionStore, image_store: &ImageStore) {
        *self.tierlists.write().await =
            futures::future::join_all(session_store.get_sessions().await.iter().map(
                async |session| {
                    Arc::new(RwLock::new(Tierlist {
                        user: session.clone(),
                        rankings: HashMap::from_iter(
                            self.config
                                .read()
                                .await
                                .0
                                .iter()
                                .map(|config| (config.0.clone(), vec![])),
                        ),
                        unranked: image_store.get_images().await,
                    }))
                },
            ))
            .await
    }

    pub async fn init_user_tierlist(&self, user_session: UserSession, image_store: &ImageStore) {
        let new_tierlist = Arc::new(RwLock::new(Tierlist {
            user: user_session.clone(),
            rankings: HashMap::from_iter(
                self.config
                    .read()
                    .await
                    .0
                    .iter()
                    .map(|config| (config.0.clone(), vec![])),
            ),
            unranked: image_store.get_images().await,
        }));
        let mut tierlists = self.tierlists.write().await;
        tierlists.push(new_tierlist);
    }

    pub async fn rankings_complete(&self) -> bool {
        for tierlist_arc in self.tierlists.read().await.iter() {
            if !tierlist_arc.read().await.unranked.is_empty() {
                return false;
            }
        }
        true
    }

    pub async fn change_rank(&self, set_rank: TierlistRankSet, user_session: Option<UserSession>) {
        match user_session {
            Some(session) => {
                for tierlist_arc in self.tierlists.read().await.iter() {
                    let mut tierlist = tierlist_arc.write().await;
                    if tierlist.user.user_id == session.user_id {
                        match set_rank.tier {
                            Some(ref tier) => {
                                let mut ok_to_remove = false;
                                match tierlist.rankings.get_mut(&tier.clone()) {
                                    None => {}
                                    Some(x) => {
                                        ok_to_remove = true;
                                        x.push(UploadedImage {
                                            filename: set_rank.filename.clone(),
                                        });
                                    }
                                };
                                if ok_to_remove {
                                    tierlist.remove_image(set_rank.filename.clone());
                                }
                            }
                            None => {
                                tierlist.remove_image(set_rank.filename.clone());
                                tierlist.unranked.push(UploadedImage {
                                    filename: set_rank.filename.clone(),
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub async fn get_tierlist(&self, user_session: Option<UserSession>) -> Tierlist {
        match user_session {
            Some(session) => {
                for tierlist_arc in self.tierlists.read().await.iter() {
                    let tierlist = tierlist_arc.read().await;
                    if tierlist.user.user_id == session.user_id {
                        return tierlist.clone();
                    }
                }
                return Tierlist::default();
            }
            _ => return Tierlist::default(),
        }
    }

    async fn compute_aggregated_rankings(&self) -> Tierlist {
        let mut image_tier_indices: HashMap<String, Vec<usize>> = HashMap::new();

        let config = self.config.read().await.clone();
        let tier_names: Vec<String> = config.0.iter().map(|(name, _)| name.clone()).collect();
        drop(config);

        let tierlists = self.tierlists.read().await;

        for tierlist_arc in tierlists.iter() {
            let tierlist = tierlist_arc.read().await;
            for (tier_name, images) in tierlist.rankings.iter() {
                if let Some(tier_idx) = tier_names.iter().position(|t| t == tier_name) {
                    for image in images.iter() {
                        image_tier_indices
                            .entry(image.filename.clone())
                            .or_insert_with(Vec::new)
                            .push(tier_idx);
                    }
                }
            }
        }

        let mut image_avg_tier: Vec<(String, usize)> = Vec::new();
        for (filename, tier_indices) in image_tier_indices.iter() {
            let avg = tier_indices.iter().sum::<usize>() as f32 / tier_indices.len() as f32;
            let rounded_tier_idx = avg.round() as usize;
            image_avg_tier.push((filename.clone(), rounded_tier_idx));
        }

        image_avg_tier.sort_by_key(|(_, idx)| *idx);

        let mut rankings: HashMap<String, Vec<UploadedImage>> = HashMap::new();
        for (filename, tier_idx) in image_avg_tier.iter() {
            let tier_idx = (*tier_idx).min(tier_names.len() - 1);
            let tier_name = &tier_names[tier_idx];

            rankings
                .entry(tier_name.clone())
                .or_insert_with(Vec::new)
                .push(UploadedImage {
                    filename: filename.clone(),
                });
        }

        Tierlist {
            user: UserSession::default(),
            rankings,
            unranked: vec![],
        }
    }

    pub async fn compute_and_cache_aggregated_rankings(&self) -> Tierlist {
        let aggregated = self.compute_aggregated_rankings().await;
        *self.aggregated_tierlist.write().await = Some(aggregated.clone());
        aggregated
    }

    pub async fn get_aggregated_rankings(&self) -> Tierlist {
        if let Some(aggregated) = self.aggregated_tierlist.read().await.as_ref() {
            aggregated.clone()
        } else {
            self.compute_aggregated_rankings().await
        }
    }

    pub async fn clear_aggregated_cache(&self) {
        *self.aggregated_tierlist.write().await = None;
    }
}
