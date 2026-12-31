use nest_rs::pipes::Trim;
use nest_rs::seaorm::expose;
use sea_orm::entity::prelude::*;

#[expose(
    name = "Org",
    service = super::service::OrgsService,
    graphql,
    soft_delete,
    timestamps
)]
#[sea_orm::model]
#[derive(Clone, Debug, DeriveEntityModel)]
#[sea_orm(table_name = "org")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    #[expose]
    pub id: Uuid,
    #[expose(input(create, update), pipe(Trim), validate(length(min = 1)))]
    pub name: String,
    #[expose]
    pub created_at: DateTimeWithTimeZone,
    #[expose]
    pub updated_at: DateTimeWithTimeZone,
    pub deleted_at: Option<DateTimeWithTimeZone>,
    #[sea_orm(has_many)]
    #[expose]
    pub posts: HasMany<crate::posts::Entity>,
    #[sea_orm(has_many)]
    #[expose]
    pub users: HasMany<crate::users::Entity>,
}

#[cfg(test)]
mod tests {
    use nest_rs::pipes::validator::Validate;

    use super::*;

    #[test]
    fn a_name_of_spaces_is_refused() {
        let sent = serde_json::json!({ "name": "   " });
        let create: CreateOrg = serde_json::from_value(sent).expect("the org decodes");
        assert!(create.validate().is_err());
    }
}
