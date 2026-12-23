use async_graphql::SimpleObject;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(name = "Post", rename_fields = "snake_case")]
pub struct Post {
    pub id: i64,
    pub directory: String,
    pub file_url: String,
    pub preview_url: String,
    pub sample_url: String,
    pub matoi_file_url: String,
    pub matoi_preview_url: String,
    pub matoi_sample_url: String,
    pub rating: String,
    pub score: i64,
    pub source: String,
    pub image: String,
    pub tags: Vec<String>,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub characters: Vec<String>,
    #[serde(default)]
    pub copyrights: Vec<String>,
    #[serde(default)]
    pub uploader: String,
    pub link: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PostResponse {
    pub success: bool,
    pub provider: &'static str,
    pub post: Option<Post>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PostsResponse {
    pub success: bool,
    pub provider: &'static str,
    pub count: usize,
    pub posts: Vec<Post>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueryCompletionResponse {
    pub success: bool,
    pub tags: Vec<String>,
}
