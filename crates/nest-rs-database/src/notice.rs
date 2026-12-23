//! What a database's notice is written under, whichever pool here it answered.

// sqlx-postgres 0.9 files a server's notice whole, and a `RAISE` quotes what it is
// given.
nest_rs_core::inventory::submit! {
    nest_rs_core::__private::LibraryClamp::new(
        "sqlx::postgres::notice",
        tracing::level_filters::LevelFilter::OFF,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_databases_notice_is_written_only_under_a_filter_naming_it() {
        use nest_rs_core::__written_under as written;

        const NOTICE: &str = "sqlx::postgres::notice";
        for directive in ["info", "trace"] {
            assert!(!written!(directive, NOTICE, ERROR), "{directive}");
        }
        assert!(written!("info,sqlx::postgres::notice=info", NOTICE, INFO));
    }
}
