use nest_rs::core::output;

use super::entity::Chirp;
use crate::authors::Author;

#[output]
pub struct ChirpDto {
    #[serde(flatten)]
    pub chirp: Chirp,
    pub author: Option<Author>,
}
