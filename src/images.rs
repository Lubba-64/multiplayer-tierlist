use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::Redirect,
};
use axum_extra::extract::Multipart;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::{auth::AuthService, get_user};

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct UploadedImage {
    pub filename: String,
}

impl UploadedImage {
    pub fn url(&self) -> String {
        format!("uploads/{}", self.filename)
    }
}

#[derive(Clone)]
pub struct ImageStore {
    images: Arc<RwLock<Vec<UploadedImage>>>,
    upload_dir: String,
}

impl ImageStore {
    pub fn new(upload_dir: String) -> Self {
        match std::fs::create_dir_all(&upload_dir) {
            Err(x) => {
                println!("{:#?}", x)
            }
            _ => {}
        };

        Self {
            images: Arc::new(RwLock::new(Vec::new())),
            upload_dir,
        }
    }

    pub async fn add_image(&mut self, image: UploadedImage) {
        self.images.write().await.push(image);
    }

    pub async fn get_images(&self) -> Vec<UploadedImage> {
        self.images.read().await.clone()
    }

    pub async fn delete_image(&mut self, filename: &str) -> bool {
        let images = &mut self.images.write().await;

        if let Some(pos) = images.iter().position(|img| img.filename == filename) {
            images.remove(pos);

            // Delete the actual file
            let filepath = self.get_upload_path(filename);
            match std::fs::remove_file(filepath) {
                Err(_x) => println!("failed to remove file"),
                Ok(_x) => {}
            }
            true
        } else {
            false
        }
    }

    pub fn get_upload_path(&self, filename: &str) -> std::path::PathBuf {
        std::path::Path::new(&self.upload_dir).join(filename)
    }

    pub fn get_image_url(&self, filename: &str) -> String {
        format!("{}/{}", self.upload_dir, filename)
    }

    pub async fn load_existing_images(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let upload_path = std::path::Path::new(&self.upload_dir);

        if !upload_path.exists() {
            return Ok(());
        }

        for entry in std::fs::read_dir(upload_path)? {
            let entry = entry?;
            let path = entry.path();

            if path.is_file() {
                if let Some(filename) = path.file_name().and_then(|f| f.to_str()) {
                    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
                        if matches!(extension, "jpg" | "jpeg" | "png" | "gif" | "webp") {
                            let image = UploadedImage {
                                filename: filename.to_string(),
                            };
                            self.add_image(image).await;
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

pub async fn upload_image(
    State(auth_service): State<AuthService>,
    headers: HeaderMap,
    State(mut image_store): State<ImageStore>,
    mut multipart: Multipart,
) -> Result<Redirect, String> {
    let (_user, is_admin) = get_user(&auth_service, &headers).await;
    if !is_admin {
        return Err("Admin authentication required".to_string());
    }
    while let Some(field) = multipart.next_field().await.map_err(|e| e.to_string())? {
        let name = field.name().unwrap_or("").to_string();
        if name == "image" {
            let file_name = field.file_name().unwrap_or("unknown").to_string();
            let data = field.bytes().await.map_err(|e| e.to_string())?;
            if data.len() > 5 * 1024 * 1024 {
                return Err(format!("File too large: {}", file_name));
            }
            let file_type = infer::get(&data)
                .map(|kind| kind.mime_type())
                .unwrap_or("application/octet-stream");
            if !file_type.starts_with("image/") {
                return Err(format!("Not an image file: {}", file_name));
            }
            let file_extension = match file_type {
                "image/jpeg" => "jpg",
                "image/png" => "png",
                "image/gif" => "gif",
                "image/webp" => "webp",
                _ => return Err(format!("Unsupported image format: {}", file_name)),
            };
            let filename = format!("{}.{}", Uuid::new_v4(), file_extension);
            let filepath = image_store.get_upload_path(&filename);
            tokio::fs::write(&filepath, &data)
                .await
                .map_err(|e| format!("Failed to save {}: {}", file_name, e))?;
            let image = UploadedImage {
                filename: filename.clone(),
            };
            image_store.add_image(image).await;
            return Ok(Redirect::to("/admin"));
        }
    }

    Err("No image file found in upload".to_string())
}

pub async fn delete_image(
    Path(image_id): Path<String>,
    State(auth_service): State<AuthService>,
    headers: HeaderMap,
    State(mut image_store): State<ImageStore>,
) -> Result<Redirect, String> {
    let (_user, is_admin) = get_user(&auth_service, &headers).await;
    if !is_admin {
        return Err("Admin authentication required".to_string());
    }
    let success = image_store.delete_image(image_id.as_str()).await;
    if success {
        Ok(Redirect::to("/admin"))
    } else {
        Err("Image not found".to_string())
    }
}
