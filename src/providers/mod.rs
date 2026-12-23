pub mod common;
pub mod danbooru_family;
pub mod gelbooru_family;
pub mod moebooru;
pub mod philomena;
pub mod realbooru;
pub mod xml_booru;

use crate::error::AppError;
use crate::models::Post;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    Danbooru,
    Gelbooru,
    Rule34,
    Tbib,
    Xbooru,
    Hypnohub,
    Safebooru,
    Yandere,
    KonachanCom,
    KonachanNet,
    E621,
    E926,
    Furbooru,
    Derpibooru,
    Realbooru,
}

impl ProviderKind {
    pub const ALL: [Self; 15] = [
        Self::Danbooru,
        Self::Gelbooru,
        Self::Rule34,
        Self::Tbib,
        Self::Xbooru,
        Self::Hypnohub,
        Self::Safebooru,
        Self::Yandere,
        Self::KonachanCom,
        Self::KonachanNet,
        Self::E621,
        Self::E926,
        Self::Furbooru,
        Self::Derpibooru,
        Self::Realbooru,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Danbooru => "danbooru",
            Self::Gelbooru => "gelbooru",
            Self::Rule34 => "rule34",
            Self::Tbib => "tbib",
            Self::Xbooru => "xbooru",
            Self::Hypnohub => "hypnohub",
            Self::Safebooru => "safebooru",
            Self::Yandere => "yandere",
            Self::KonachanCom => "konachan_com",
            Self::KonachanNet => "konachan_net",
            Self::E621 => "e621",
            Self::E926 => "e926",
            Self::Furbooru => "furbooru",
            Self::Derpibooru => "derpibooru",
            Self::Realbooru => "realbooru",
        }
    }

    pub const fn allowed_media_domains(self) -> &'static [&'static str] {
        match self {
            Self::Danbooru => &["donmai.us"],
            Self::Derpibooru => &["derpibooru.org", "derpicdn.net"],
            Self::E621 => &["e621.net"],
            Self::E926 => &["e926.net"],
            Self::Furbooru => &["furbooru.org", "furrycdn.org"],
            Self::Gelbooru => &["gelbooru.com"],
            Self::Rule34 => &["rule34.xxx"],
            Self::Tbib => &["tbib.org"],
            Self::Hypnohub
            | Self::KonachanCom
            | Self::KonachanNet
            | Self::Realbooru
            | Self::Safebooru
            | Self::Xbooru
            | Self::Yandere => &[],
        }
    }

    pub const fn media_referer(self) -> Option<&'static str> {
        match self {
            Self::Gelbooru => Some("https://gelbooru.com/"),
            Self::Hypnohub => Some("https://hypnohub.net/"),
            Self::KonachanCom => Some("https://konachan.com/"),
            Self::KonachanNet => Some("https://konachan.net/"),
            Self::Realbooru => Some("https://realbooru.com/"),
            Self::Safebooru => Some("https://safebooru.org/"),
            Self::Xbooru => Some("https://xbooru.com/"),
            Self::Yandere => Some("https://yande.re/"),
            Self::Danbooru
            | Self::Rule34
            | Self::Tbib
            | Self::E621
            | Self::E926
            | Self::Furbooru
            | Self::Derpibooru => None,
        }
    }

    pub fn posts_cache_key(self, tags: &str, limit: usize, page: usize) -> String {
        format!("{}:posts:{tags}:{limit}:{page}", self.slug())
    }

    pub fn post_cache_key(self, id: i64) -> String {
        format!("{}:post:{id}", self.slug())
    }

    pub async fn fetch_posts(
        self,
        state: &AppState,
        tags: &str,
        limit: usize,
        page: usize,
    ) -> Result<Vec<Post>, AppError> {
        match self {
            Self::Danbooru => danbooru_family::fetch_danbooru(state, tags, limit, page).await,
            Self::E621 => danbooru_family::fetch_e6xx(state, false, tags, limit, page).await,
            Self::E926 => danbooru_family::fetch_e6xx(state, true, tags, limit, page).await,
            Self::Gelbooru => gelbooru_family::fetch_gelbooru(state, tags, limit, page).await,
            Self::Rule34 => gelbooru_family::fetch_rule34(state, tags, limit, page).await,
            Self::Hypnohub | Self::Safebooru | Self::Tbib | Self::Xbooru => {
                xml_booru::fetch_xml_booru(self, state, tags, limit, page).await
            }
            Self::Yandere | Self::KonachanCom | Self::KonachanNet => {
                moebooru::fetch_moebooru(self, state, tags, limit, page).await
            }
            Self::Derpibooru => philomena::fetch_philomena(state, false, tags, limit, page).await,
            Self::Furbooru => philomena::fetch_philomena(state, true, tags, limit, page).await,
            Self::Realbooru => realbooru::fetch_realbooru(state, tags, limit, page).await,
        }
    }

    pub async fn fetch_post(self, state: &AppState, id: i64) -> Result<Option<Post>, AppError> {
        match self {
            Self::Danbooru => danbooru_family::fetch_danbooru_post(state, id).await,
            Self::E621 => danbooru_family::fetch_e6xx_post(state, false, id).await,
            Self::E926 => danbooru_family::fetch_e6xx_post(state, true, id).await,
            Self::Gelbooru => gelbooru_family::fetch_gelbooru_post(state, id).await,
            Self::Rule34 => gelbooru_family::fetch_rule34_post(state, id).await,
            Self::Hypnohub | Self::Safebooru | Self::Tbib | Self::Xbooru => {
                xml_booru::fetch_xml_booru_post(self, state, id).await
            }
            Self::Yandere | Self::KonachanCom | Self::KonachanNet => {
                moebooru::fetch_moebooru_post(self, state, id).await
            }
            Self::Derpibooru => philomena::fetch_philomena_post(state, false, id).await,
            Self::Furbooru => philomena::fetch_philomena_post(state, true, id).await,
            Self::Realbooru => realbooru::fetch_realbooru_post(state, id).await,
        }
    }

    pub async fn query_completion(
        self,
        state: &AppState,
        query: &str,
    ) -> Result<Vec<String>, AppError> {
        match self {
            Self::Danbooru => danbooru_family::complete_danbooru(state, query).await,
            Self::E621 => danbooru_family::complete_e6xx(state, false, query).await,
            Self::E926 => danbooru_family::complete_e6xx(state, true, query).await,
            Self::Gelbooru => gelbooru_family::complete_gelbooru(state, query).await,
            Self::Rule34 => gelbooru_family::complete_rule34(state, query).await,
            Self::Hypnohub | Self::Safebooru | Self::Tbib | Self::Xbooru => {
                xml_booru::complete_xml_booru(self, state, query).await
            }
            Self::Yandere | Self::KonachanCom | Self::KonachanNet => {
                moebooru::complete_moebooru(self, state, query).await
            }
            Self::Derpibooru => philomena::complete_philomena(state, false, query).await,
            Self::Furbooru => philomena::complete_philomena(state, true, query).await,
            Self::Realbooru => realbooru::complete_realbooru(state, query).await,
        }
    }
}
