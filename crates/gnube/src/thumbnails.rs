//! Video thumbnails, cached in memory and on disk.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};

pub struct Thumbnails {
    dir: PathBuf,
    memory: RefCell<HashMap<String, gdk::Texture>>,
}

impl Thumbnails {
    pub fn new(dir: PathBuf) -> Rc<Thumbnails> {
        Rc::new(Thumbnails { dir, memory: RefCell::default() })
    }

    /// Shows the picture at `url` in `picture` once it is loaded.
    pub fn set(self: &Rc<Self>, picture: &gtk::Picture, url: Option<&str>) {
        let Some(url) = url else { return };
        if let Some(texture) = self.memory.borrow().get(url) {
            picture.set_paintable(Some(texture));
            return;
        }
        let (this, url, picture) = (self.clone(), url.to_string(), picture.downgrade());
        glib::spawn_future_local(async move {
            if let Some(texture) = this.load(&url).await
                && let Some(picture) = picture.upgrade()
            {
                picture.set_paintable(Some(&texture));
            }
        });
    }

    /// Shows the picture at `url` in `avatar` once it is loaded.
    pub fn set_avatar(self: &Rc<Self>, avatar: &adw::Avatar, url: &str) {
        let (this, url, avatar) = (self.clone(), url.to_string(), avatar.downgrade());
        glib::spawn_future_local(async move {
            if let Some(texture) = this.texture(&url).await
                && let Some(avatar) = avatar.upgrade()
            {
                avatar.set_custom_image(Some(&texture));
            }
        });
    }

    async fn texture(&self, url: &str) -> Option<gdk::Texture> {
        let cached = self.memory.borrow().get(url).cloned();
        match cached {
            Some(texture) => Some(texture),
            None => self.load(url).await,
        }
    }

    async fn load(&self, url: &str) -> Option<gdk::Texture> {
        let name = glib::compute_checksum_for_string(glib::ChecksumType::Sha256, url)?;
        let file = self.dir.join(name.as_str());
        let texture = match std::fs::read(&file) {
            Ok(bytes) => gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()?,
            Err(_) => {
                let bytes = crate::http::get(url).await.ok()?;
                let texture = gdk::Texture::from_bytes(&bytes).ok()?;
                let _ = std::fs::create_dir_all(&self.dir);
                let _ = std::fs::write(&file, &bytes);
                texture
            }
        };
        self.memory.borrow_mut().insert(url.to_string(), texture.clone());
        Some(texture)
    }
}
