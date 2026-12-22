//! `#[expose]`'s keys, each where nothing would read it and each refused at
//! itself, naming what to add or drop: an ignored key says the entity does what
//! it does not.

mod service_without_graphql {
    use nest_rs::seaorm::expose;

    #[expose(name = "Thing", service = ThingsService)]
    pub struct Model {
        pub id: i32,
    }
}

mod complexity_without_graphql {
    use nest_rs::seaorm::expose;

    #[expose(name = "Thing")]
    pub struct Model {
        #[expose(complexity = 5)]
        pub name: String,
    }
}

mod input_on_the_primary_key {
    use nest_rs::seaorm::expose;

    #[expose(name = "Thing")]
    pub struct Model {
        #[sea_orm(primary_key)]
        #[expose(input(create))]
        pub id: i32,
    }
}

mod input_on_a_stamped_column {
    use nest_rs::seaorm::expose;

    #[expose(name = "Thing", timestamps)]
    pub struct Model {
        #[expose(input(create))]
        pub created_at: DateTimeWithTimeZone,
    }
}

mod input_on_an_ignored_field {
    use nest_rs::seaorm::expose;

    #[expose(name = "Thing")]
    pub struct Model {
        #[sea_orm(ignore)]
        #[expose(input(create))]
        pub total: i32,
    }
}

mod a_rule_no_input_checks {
    use nest_rs::seaorm::expose;

    #[expose(name = "Thing")]
    pub struct Model {
        #[expose(validate(email))]
        pub email: String,
    }
}

mod an_empty_input {
    use nest_rs::seaorm::expose;

    #[expose(name = "Thing")]
    pub struct Model {
        #[expose(input())]
        pub name: String,
    }
}

fn main() {}
