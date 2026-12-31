use nest_rs::core::wire_enum;
use nest_rs::pipes::Trim;
use nest_rs::seaorm::expose;
use sea_orm::entity::prelude::*;

#[wire_enum(graphql)]
#[derive(EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "String(StringLen::None)")]
#[serde(rename_all = "lowercase")]
pub enum PostStatus {
    #[sea_orm(string_value = "draft")]
    Draft,
    #[sea_orm(string_value = "published")]
    Published,
}

#[expose(
    name = "Post",
    service = crate::posts::PostsService,
    graphql,
    soft_delete,
    timestamps
)]
#[sea_orm::model]
#[derive(Clone, Debug, DeriveEntityModel)]
#[sea_orm(table_name = "post")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    #[expose]
    pub id: Uuid,
    #[expose]
    pub org_id: Uuid,
    #[expose]
    pub author_id: Uuid,
    #[expose(
        input(create, update),
        pipe(Trim),
        validate(length(min = 1, max = 200))
    )]
    pub title: String,
    #[expose(input(create, update), validate(length(min = 1, max = 100_000)))]
    #[sea_orm(column_type = "Text")]
    pub body: String,
    #[expose(default = PostStatus::Draft)]
    pub status: PostStatus,
    #[expose]
    pub created_at: DateTimeWithTimeZone,
    #[expose]
    pub updated_at: DateTimeWithTimeZone,
    pub deleted_at: Option<DateTimeWithTimeZone>,
    #[sea_orm(belongs_to, from = "org_id", to = "id")]
    #[expose]
    pub org: HasOne<crate::orgs::Entity>,
    #[sea_orm(belongs_to, from = "author_id", to = "id")]
    #[expose]
    pub author: HasOne<crate::users::Entity>,
}

#[cfg(test)]
mod tests {
    use nest_rs::pipes::validator::Validate;

    use super::*;

    #[test]
    fn a_title_of_spaces_is_refused() {
        let sent = serde_json::json!({ "title": "   ", "body": "Big news" });
        let create: CreatePost = serde_json::from_value(sent).expect("the post decodes");
        assert!(create.validate().is_err());
    }
}
