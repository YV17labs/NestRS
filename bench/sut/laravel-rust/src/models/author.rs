use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model]
pub struct Author {
    pub id: Uuid,
    pub username: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
