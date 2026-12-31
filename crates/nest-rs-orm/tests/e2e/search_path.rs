//! No statement of `Repo` calls what another role left on the app's search path (CVE-2018-1058):
//! an operator or a function nearer than the server's own to a `varchar`, to an enum, to an array
//! or to a domain, nor a domain of a type's own name, whose check is a function. Nor do a draft and
//! `seed`, which read the catalog.

use std::net::IpAddr;

use nest_rs_authz::{Create, Delete, Read, Update};
use nest_rs_database::__private::{
    BelongsTo, BelongsToMany, Condition, Date, Decimal, Entity as _, HasMany, Json, Link,
    LocalDateTime, Time, Timestamp,
};
use nest_rs_orm::__private::{
    Answer, Insertion, Outcome, Repo, RepoError, Upsertion, advisory_lock, drafted,
    resolve_unique_slug, try_advisory_lock,
};
use nest_rs_orm_macros::{column_enum, condition, entity, expression};
use uuid::Uuid;

use crate::accounts::Region;
use crate::blog::{Failed, For, ability, unit, unknown};
use crate::lab::Lab;
use crate::seed::{Seed, shop};

#[column_enum(type = "stage")]
enum Stage {
    Packed,
    Sent,
}

/// No column of it is of the very type its values are bound in, or it is of one whose operators the
/// server has for any array or any enum.
#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
#[entity]
struct Parcel {
    #[column(key)]
    code: String,
    #[column(tenant)]
    org_id: i64,
    #[column(unique)]
    label: String,
    stage: Stage,
    tags: Vec<String>,
    weight: i64,
    details: Json<serde_json::Value>,
    inside: Option<String>,
    #[relation(key = inside, on_delete = cascade)]
    holder: BelongsTo<Parcel>,
    closed_by: Option<String>,
    #[relation(key = closed_by, on_delete = cascade)]
    lid: BelongsTo<Parcel>,
    deleted_at: Option<Timestamp>,
    #[relation(key = inside)]
    held: HasMany<Parcel>,
    #[relation(key = (code, other))]
    beside: BelongsToMany<Parcel, Beside>,
}

/// That a parcel stands beside another.
#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
#[entity]
struct Beside {
    #[column(key)]
    code: String,
    #[relation(key = code)]
    parcel: BelongsTo<Parcel>,
    #[column(key)]
    other: String,
    #[relation(key = other)]
    to: BelongsTo<Parcel>,
    #[column(tenant)]
    org_id: i64,
    #[column(default)]
    gap: i64,
}

const PARCELS: &str = r#"
    CREATE TYPE stage AS ENUM ('packed', 'sent');
    CREATE DOMAIN org AS bigint;
    CREATE DOMAIN grams AS bigint;
    CREATE DOMAIN details AS jsonb;
    CREATE DOMAIN instant AS timestamptz;
    CREATE TABLE parcel (
        code varchar PRIMARY KEY,
        org_id org NOT NULL,
        label varchar NOT NULL,
        stage stage NOT NULL,
        tags text[] NOT NULL,
        weight grams NOT NULL,
        details details NOT NULL,
        inside varchar REFERENCES parcel ON DELETE CASCADE,
        closed_by varchar REFERENCES parcel ON DELETE CASCADE,
        deleted_at instant
    );
    CREATE UNIQUE INDEX ON parcel (label) WHERE deleted_at IS NULL;
    CREATE TABLE beside (
        code varchar REFERENCES parcel, other varchar REFERENCES parcel, org_id org NOT NULL,
        gap grams NOT NULL DEFAULT 0, PRIMARY KEY (code, other)
    );
    CREATE TABLE sample (
        id uuid PRIMARY KEY, tiny int2 NOT NULL, small int4 NOT NULL, big int8 NOT NULL,
        yes bool NOT NULL, near float4 NOT NULL, exact float8 NOT NULL, host inet NOT NULL,
        price numeric NOT NULL, day date NOT NULL, hour time NOT NULL, local timestamp NOT NULL,
        at timestamptz NOT NULL, bytes bytea NOT NULL, note text, stages stage[] NOT NULL,
        held jsonb NOT NULL
    );
    INSERT INTO parcel VALUES
        ('lid', 7, 'C', 'packed', '{}', 1, '{}', NULL, NULL, now()),
        ('box', 7, 'B', 'sent', '{b}', 1, '{}', 'crate', 'lid', NULL),
        ('crate', 7, 'A', 'packed', '{a}', 3, '{"fragile":true,"layers":2,"marks":["up"]}',
            NULL, NULL, NULL);"#;

/// A column of each type a statement of ours names.
#[entity]
#[derive(PartialEq)]
struct Sample {
    id: Uuid,
    tiny: i16,
    small: i32,
    big: i64,
    yes: bool,
    near: f32,
    exact: f64,
    host: IpAddr,
    price: Decimal,
    day: Date,
    hour: Time,
    local: LocalDateTime,
    at: Timestamp,
    bytes: Vec<u8>,
    note: Option<String>,
    stages: Vec<Stage>,
    held: Json<serde_json::Value>,
}

/// What is nearer than each operator, function and type of the server's to what a row is asked, and
/// to what a session opens with, on a path that says it first: it raises once called.
const TRAPS: &str = "
    CREATE SCHEMA nearer;
    DO $$
    DECLARE
        near record;
        nth int := 0;
        body text := $f$LANGUAGE plpgsql AS 'BEGIN RAISE EXCEPTION ''sprung''; END'$f$;
    BEGIN
        FOR near IN
            SELECT * FROM (VALUES ('varchar', 'text'), ('varchar', 'varchar'), ('org', 'bigint'),
                    ('grams', 'bigint'), ('instant', 'timestamptz'), ('stage', 'stage'),
                    ('text[]', 'text[]'), ('text', 'text'), ('jsonb', 'jsonb')) took (l, r),
                (VALUES ('='), ('<>'), ('<'), ('<='), ('>'), ('>=')) operators (o),
                (VALUES ('boolean')) answered (a)
            UNION ALL VALUES ('varchar', 'text', '~~', 'boolean'),
                ('varchar', 'text', '~~*', 'boolean'), ('text[]', 'text[]', '@>', 'boolean'),
                ('text[]', 'text[]', '&&', 'boolean'), ('details', 'jsonb', '@>', 'boolean'),
                ('details', 'text', '?', 'boolean'), ('details', 'text[]', '#>', 'jsonb'),
                ('grams', 'bigint', '+', 'bigint'), ('grams', 'bigint', '-', 'bigint'),
                ('bigint', 'grams', '-', 'bigint'), ('grams', 'bigint', '*', 'bigint'),
                ('oid', 'oid', '=', 'boolean'), ('smallint', 'smallint', '=', 'boolean'),
                ('smallint', 'integer', '=', 'boolean'), ('bigint', 'integer', '>', 'boolean'),
                ('bigint', 'integer', '+', 'bigint'), ('bigint', 'bigint', '-', 'bigint'),
                ('bigint', 'bigint', '/', 'bigint'), ('bigint', 'bigint', '<', 'boolean'),
                ('bigint', 'bigint', '<=', 'boolean'), ('bigint', 'bigint', '>', 'boolean'),
                ('bigint', 'bigint', '>=', 'boolean')
        LOOP
            nth := nth + 1;
            EXECUTE format('CREATE FUNCTION nearer.sprung%s(%s, %s) RETURNS %s %s',
                nth, near.l, near.r, near.a, body);
            EXECUTE format('CREATE OPERATOR nearer.%s (LEFTARG = %s, RIGHTARG = %s,
                FUNCTION = nearer.sprung%s)', near.o, near.l, near.r, nth);
        END LOOP;
        FOR near IN VALUES ('lower(varchar)', 'text'), ('unnest(text[])', 'SETOF text'),
            ('unnest(timestamptz[])', 'SETOF timestamptz'),
            ('array_position(text[], varchar)', 'int'), ('array_position(text[], text)', 'int'),
            ('array_append(text[], text)', 'text[]'), ('cardinality(text[])', 'int'),
            ('jsonb_typeof(details)', 'text'), ('count(grams)', 'bigint'),
            ('sum(grams)', 'numeric'), ('avg(grams)', 'numeric'), ('min(grams)', 'bigint'),
            ('max(grams)', 'bigint'), ('counted(bigint)', 'bigint'),
            ('pg_advisory_xact_lock(bigint)', 'void'), ('current_setting(text)', 'text'),
            ('pg_try_advisory_xact_lock(bigint)', 'boolean'),
            ('jsonb_path_exists(details, jsonpath, jsonb)', 'boolean'),
            ('jsonb_path_query_first(jsonb, jsonpath, text, boolean)', 'jsonb'),
            ('pg_stat_get_xact_tuples_inserted(oid)', 'bigint'),
            ('pg_partition_ancestors(regclass)', 'TABLE (relid regclass)'),
            ('has_schema_privilege(oid, text)', 'boolean'),
            ('has_table_privilege(oid, text)', 'boolean'),
            ('has_sequence_privilege(oid, text)', 'boolean'),
            ('format(text, name, name, name, name, name)', 'text'), ('max(bigint)', 'bigint'),
            ('nextval(regclass)', 'bigint'), ('setval(regclass, bigint)', 'bigint')
        LOOP
            EXECUTE format('CREATE FUNCTION nearer.%s RETURNS %s %s',
                near.column1, near.column2, body);
        END LOOP;
        CREATE AGGREGATE nearer.count(*) (SFUNC = nearer.counted, STYPE = bigint);
        EXECUTE 'CREATE FUNCTION nearer.typed(anyelement) RETURNS boolean ' || body;
        FOR near IN SELECT typname FROM pg_type
            WHERE typnamespace = 'pg_catalog'::regnamespace AND typname IN ('uuid', 'text', 'int2',
                'int4', 'int8', 'bool', 'timestamptz', 'float4', 'float8', 'inet', 'numeric',
                'date', 'time', 'timestamp', 'bytea', 'jsonb', 'jsonpath', 'oid', 'regclass',
                'regtype')
        LOOP
            EXECUTE format('CREATE DOMAIN nearer.%1$I AS pg_catalog.%1$I CHECK (nearer.typed(VALUE))',
                near.typname);
        END LOOP;
        EXECUTE format('ALTER DATABASE %I SET search_path = nearer, pg_catalog, public',
            current_database());
    END $$";

/// One of org 7, whose parcels are theirs while they are packed.
fn seven() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(7);
        org.can(Read, Parcel);
        org.can((Read, Create, Update, Delete), Beside);
        org.can((Create, Update, Delete), Parcel)
            .when(Parcel::stage.eq(Stage::Packed));
    }))
}

fn new(code: &str, label: &str) -> NewParcel {
    NewParcel {
        code: code.into(),
        label: label.into(),
        stage: Stage::Packed,
        tags: vec!["n".into()],
        weight: 2,
        details: Json(serde_json::json!({})),
        inside: Some("crate".into()),
        closed_by: None,
    }
}

/// Conditions the crate alone meets, one for each operator and function a condition writes, on each
/// type a nearer one may be left for.
fn met_by_the_crate() -> Vec<Condition<Parcel>> {
    let (code, tags) = (Parcel::code, Parcel::tags);
    let (weight, details) = (Parcel::weight, Parcel::details);
    let parcels = || Repo::<Parcel>::scoped(Read);
    vec![
        code.eq("crate"),
        code.ne("box"),
        code.gt("box"),
        code.gte("crate"),
        Parcel::label.lt("B"),
        Parcel::label.lte("A"),
        code.is_in(["crate"]),
        code.not_in(["box"]),
        code.like("cr%"),
        code.ilike("CR%"),
        code.ignore_case().eq("CRATE"),
        code.ignore_case().is_in(["CRATE"]),
        Parcel::inside.is_distinct_from("crate"),
        Parcel::stage.eq(Stage::Packed),
        Parcel::stage.is_in([Stage::Packed]),
        Parcel::stage.is_distinct_from(Stage::Sent),
        tags.eq(vec!["a"]),
        tags.contains("a"),
        tags.overlaps(["a"]),
        tags.len().eq(1) & tags.contains("a"),
        weight.gt(1),
        (weight + 1).eq(4),
        (weight - 1).eq(2),
        (10 - weight).eq(7),
        (weight * 2).eq(6),
        details.path("fragile").eq(true),
        details.path("layers").gt(1),
        details.path("marks").contains("up"),
        details.path("marks").len().eq(1),
        details.has_key("fragile"),
        !Parcel::holder.has(code.eq("crate")),
        condition!("{code} OPERATOR(pg_catalog.=) {\"crate\"}"),
        expression!("pg_catalog.length({code})" as i32).eq(5),
        // The values of a select, never null and not, and the one value of another.
        code.is_in(parcels().filter(weight.gt(1)).select(code)),
        code.not_in(parcels().filter(weight.lt(2)).select(code)),
        code.is_in(parcels().select(Parcel::inside)),
        Parcel::inside.is_null() | Parcel::inside.not_in(parcels().select(code)),
        code.is_in(parcels().group_by(code).having(weight.sum().gt(1))),
        code.ignore_case()
            .is_in(parcels().filter(weight.gt(1)).select(code)),
        Parcel::stage.is_in(parcels().filter(weight.gt(1)).select(Parcel::stage)),
        code.eq(parcels().aggregate(code.max())),
        weight.eq(parcels().aggregate(weight.max())),
        (weight - 1).eq(parcels().count()),
    ]
}

/// Name each type as a value is written, as one is compared, and as a list of them is.
async fn every_type_named() -> Result<(), RepoError> {
    let new = NewSample {
        tiny: 1,
        small: 2,
        big: 3,
        yes: true,
        near: 0.5,
        exact: 0.25,
        host: IpAddr::from([127, 0, 0, 1]),
        price: "12.50".parse().expect("a number"),
        day: "2026-01-01".parse().expect("a day"),
        hour: "10:30:00".parse().expect("an hour"),
        local: "2026-01-01T10:30:00".parse().expect("a time"),
        at: "2026-01-01T23:30:00Z".parse().expect("an instant"),
        bytes: vec![1],
        note: None,
        stages: vec![Stage::Sent],
        held: Json(serde_json::json!({ "a": 1 })),
    };
    let samples = || Repo::<Sample>::unscoped();
    let kept = samples().insert(new.clone()).await?;
    let one = kept.clone();
    let asked = [
        Sample::id.eq(one.id) & Sample::id.is_in([one.id]),
        Sample::tiny.eq(1) & Sample::tiny.is_in([1]),
        Sample::small.eq(2) & Sample::small.is_in([2]),
        Sample::big.eq(3) & Sample::big.is_in([3]),
        Sample::yes.eq(true) & Sample::yes.is_in([true]),
        Sample::near.eq(0.5) & Sample::near.is_in([0.5]),
        Sample::exact.eq(0.25) & Sample::exact.is_in([0.25]),
        Sample::host.eq(one.host) & Sample::host.is_in([one.host]),
        Sample::price.eq(one.price) & Sample::price.is_in([one.price]),
        Sample::day.eq(one.day) & Sample::day.is_in([one.day]),
        Sample::hour.eq(one.hour) & Sample::hour.is_in([one.hour]),
        Sample::local.eq(one.local) & Sample::local.is_in([one.local]),
        Sample::at.eq(one.at) & Sample::at.is_in([one.at]),
        Sample::bytes.eq(vec![1]) & Sample::bytes.is_in([vec![1]]),
        Sample::note.is_distinct_from("a"),
        Sample::stages.contains(Stage::Sent),
        // Past midnight there.
        Sample::at.date_in("Europe/Paris").ne(one.day),
    ];
    for (place, asked) in asked.into_iter().enumerate() {
        let met = samples().filter(asked).one().await?;
        assert_eq!(met.as_ref(), Some(&kept), "condition {place}");
    }
    samples().update(kept.id).set(Sample::note, "b").await?;
    let both = samples().insert_many([new.clone(), new]).await?;
    assert_eq!(both.len(), 2);
    Ok(())
}

#[tokio::test]
async fn no_statement_calls_what_another_role_left_on_the_apps_path() {
    let mut lab = Lab::new().await;
    lab.execute(PARCELS).await;
    lab.execute(TRAPS).await;
    let _opened = lab.session().await;
    let pool = lab.pool();
    let mut sprung = Vec::new();
    for (place, condition) in met_by_the_crate().into_iter().enumerate() {
        let read = Repo::<Parcel>::scoped(Read).filter(condition).all();
        let read = unit(pool.clone(), seven(), read).await;
        let met = read.is_ok_and(|met| matches!(&met[..], [one] if one.code == "crate"));
        sprung.extend((!met).then_some(place));
    }
    assert_eq!(sprung, [0; 0], "conditions not answered by the crate alone");
    for order in [
        Parcel::code.in_order_of(["crate"]),
        Parcel::code.ignore_case().desc(),
    ] {
        let read = Repo::<Parcel>::scoped(Read).order_by(order).all();
        let read = unit(pool.clone(), seven(), read).await;
        let read = read.expect("its rows");
        assert!(matches!(&read[..], [first, _] if first.code == "crate"));
    }
    let walked = unit(pool.clone(), seven(), async {
        let mut walk = Repo::<Parcel>::scoped(Read).chunks(1);
        let mut codes = Vec::new();
        while let Some(read) = walk.next().await? {
            codes.extend(read.into_iter().map(|parcel| parcel.code));
        }
        Ok(codes)
    });
    assert_eq!(walked.await.expect("one by one"), ["box", "crate"]);
    let locked = unit(pool.clone(), seven(), async {
        let theirs = Parcel::holder.has(Parcel::code.eq("crate"));
        let held = Repo::<Parcel>::scoped(Read).filter(theirs).for_update();
        held.skip_locked().all().await
    });
    assert_eq!(locked.await.expect("the box").len(), 1);
    let named = unit(pool.clone(), seven(), async {
        advisory_lock("parcels").await?;
        try_advisory_lock("parcels").await
    });
    assert!(named.await.expect("a name of theirs"));
    let added = unit(pool.clone(), seven(), async {
        let weight = Parcel::weight;
        let of_all = (
            weight.count(),
            weight.count_distinct(),
            weight.sum(),
            weight.avg(),
            weight.min(),
            weight.max(),
        );
        let parcels = || Repo::<Parcel>::scoped(Read);
        assert_eq!(parcels().count().await?, 2);
        let free = resolve_unique_slug(Parcel::label, "Box", "parcel", None).await?;
        assert_eq!(free, "box");
        parcels().aggregate(of_all).await
    });
    let two = Decimal::from(2);
    let told = (2, 2, Some(4), Some(two), Some(1), Some(3));
    assert_eq!(added.await.expect("what they weigh"), told);
    let linked = unit(pool.clone(), seven(), async {
        let link = |other: &str, gap| Link::to(other.to_owned()).set(Beside::gap, gap);
        let beside = || Parcel::beside;
        Repo::attach(beside(), "box".into(), [link("box", 1), link("crate", 1)]).await?;
        let synced = Repo::sync(beside(), "box".into(), [link("crate", 2)]).await?;
        assert_eq!((synced.updated.len(), synced.detached.len()), (1, 1));
        let read = Repo::<Parcel>::scoped(Read).of(beside(), "box".into());
        assert_eq!(read.all().await?.len(), 1);
        Repo::detach(beside(), "box".into(), ["crate".to_owned()]).await
    });
    assert_eq!(linked.await.expect("what is beside the box"), 1);
    let sample = unit(pool.clone(), For::Job, every_type_named());
    sample.await.expect("a sample");
    let related = unit(pool.clone(), seven(), async {
        let first = Parcel::held.order_by(Parcel::code.asc()).limit(1);
        let read = Repo::<Parcel>::scoped(Read).filter(Parcel::code.eq("crate"));
        let read = read.with(Parcel::held.with(Parcel::holder)).with(first);
        Ok(read.one().await?.expect("the crate"))
    });
    let (_, held, first) = related.await.expect("what it holds");
    assert!(matches!(&held[..], [(one, Some(of))] if one.code == "box" && of.code == "crate"));
    assert!(matches!(&first[..], [one] if one.code == "box"));
    let written = unit(pool.clone(), seven(), async {
        let inserted = Repo::insert(new("bag", "C")).await?;
        let (weight, place) = (Parcel::weight + 1, Parcel::details.path(["a", "b"]));
        let packed = Repo::<Parcel>::update(inserted.code).set(Parcel::weight, weight);
        let packed = packed.set(Parcel::tags, Parcel::tags.append("m"));
        let packed = packed.set(Parcel::closed_by, "crate");
        assert_eq!(packed.set(place, 1).await?.tags, ["n", "m"]);
        Repo::insert(new("bag", "C"))
            .or_existing(Parcel::label)
            .await?;
        Repo::insert(new("bag", "C"))
            .or_update(Parcel::label)
            .await?;
        let both = [new("one", "O"), new("two", "T")];
        let parcels = |rows| Repo::<Parcel>::insert_many(rows);
        assert_eq!(parcels(both.clone()).await?[1].tags, ["n"]);
        let met = parcels(both.clone()).or_existing(Parcel::label).await?;
        assert!(matches!(&met[..], [Insertion::Existing(_), _]));
        let met = parcels(both).or_update(Parcel::label);
        let met = met.set(Parcel::weight, Parcel::weight + 1).await?;
        assert!(matches!(&met[..], [Upsertion::Updated(_), _]));
        let first = Repo::<Parcel>::update_many(Parcel::code.eq("bag"));
        let first = first.set(Parcel::weight, 4).order_by(Parcel::code.asc());
        assert_eq!(first.limit(1).await?, 1);
        Ok::<_, RepoError>(())
    });
    written.await.expect("a parcel of theirs");
    let refused = unit(pool.clone(), seven(), async {
        let mut inside = new("sack", "D");
        inside.inside = Some("lid".into());
        assert_eq!(unknown(Repo::insert(inside).await), ["inside"]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    // What is inside the crate goes with it and comes back, but the box, whose lid was deleted.
    let left_live = |back: bool| {
        unit(pool.clone(), seven(), async move {
            match back {
                false => Repo::<Parcel>::soft_delete("crate".to_owned()).await?,
                true => drop(Repo::<Parcel>::restore("crate".to_owned()).await?),
            }
            Ok(Repo::<Parcel>::all().await?.len())
        })
    };
    assert_eq!(left_live(false).await.expect("a parcel of theirs"), 0);
    assert_eq!(left_live(true).await.expect("a parcel of theirs"), 4);
    let erased = unit(pool.clone(), seven(), async {
        let bags = Repo::<Parcel>::delete_many(Parcel::code.eq("bag"));
        assert_eq!(bags.limit(1).await?, 1);
        Repo::<Parcel>::delete("crate".to_owned()).await
    });
    erased.await.expect("a parcel of theirs");
}

#[tokio::test]
async fn no_seeder_calls_what_another_role_left_on_the_apps_path() {
    let mut lab = Lab::holding(shop()).await;
    lab.execute(PARCELS).await;
    lab.execute(TRAPS).await;
    let seed = Seed::on(&lab);
    // Its counter goes past the keys one by one, then at once.
    for far in [
        "SELECT",
        "TRUNCATE country CASCADE; \
         ALTER SEQUENCE country_id_seq MINVALUE -1000000 RESTART -1000000",
    ] {
        lab.execute(far).await;
        seed.run("numbered", 0);
        let next = "(SELECT code FROM country WHERE id = 41) = 'de'";
        assert!(lab.is(next).await, "{far}");
    }
}

/// What is nearer than each operator and function of the server's to what a draft asks the catalog
/// for the text of: it raises once called.
const CATALOG_TRAPS: &str = "
    CREATE SCHEMA nearer;
    DO $$
    DECLARE
        near record;
        nth int := 0;
        body text := $f$LANGUAGE plpgsql AS 'BEGIN RAISE EXCEPTION ''sprung''; END'$f$;
    BEGIN
        FOR near IN VALUES ('oid', 'oid', '=', 'boolean'), ('oid', 'oid', '<>', 'boolean'),
            ('oid', 'regclass', '=', 'boolean'), ('smallint', 'smallint', '=', 'boolean'),
            ('integer', 'smallint', '=', 'boolean'), ('smallint', 'integer', '>', 'boolean'),
            ('smallint', 'integer', '<>', 'boolean'), ('bigint', 'integer', '>', 'boolean'),
            ('name', 'text', '=', 'boolean'), ('name', 'text', '<>', 'boolean'),
            ('name', 'text', '!~~', 'boolean'), ('\"char\"', '\"char\"', '=', 'boolean'),
            ('\"char\"', '\"char\"', '<>', 'boolean'), ('text', 'text', '=', 'boolean'),
            ('text', 'text', '||', 'text'), ('smallint', 'integer', '-', 'integer')
        LOOP
            nth := nth + 1;
            EXECUTE format('CREATE FUNCTION nearer.sprung%s(%s, %s) RETURNS %s %s',
                nth, near.column1, near.column2, near.column4, body);
            EXECUTE format('CREATE OPERATOR nearer.%s (LEFTARG = %s, RIGHTARG = %s,
                FUNCTION = nearer.sprung%s)', near.column3, near.column1, near.column2, nth);
        END LOOP;
        FOR near IN VALUES ('set_config(text, text, boolean)', 'text'),
            ('current_setting(text)', 'text'), ('current_schemas(boolean)', 'name[]'),
            ('pg_get_keywords()', 'TABLE (word text, catcode text)'),
            ('pg_relation_size(oid)', 'bigint'), ('pg_partition_tree(oid)', 'TABLE (relid oid)'),
            ('format_type(oid, integer)', 'text'), ('pg_get_expr(pg_node_tree, oid)', 'text'),
            ('pg_describe_object(oid, oid, integer)', 'text'),
            ('pg_get_indexdef(oid, integer, boolean)', 'text'),
            ('pg_get_constraintdef(oid, boolean)', 'text'), ('quote_ident(name)', 'text'),
            ('unnest(smallint[])', 'SETOF smallint'), ('unnest(int2vector)', 'SETOF smallint'),
            ('unnest(oidvector)', 'SETOF oid'),
            ('json_build_object(text, name, text, name)', 'json'),
            ('json_build_object(text, name[], text, name[])', 'json')
        LOOP
            EXECUTE format('CREATE FUNCTION nearer.%s RETURNS %s %s',
                near.column1, near.column2, body);
        END LOOP;
        EXECUTE format('ALTER DATABASE %I SET search_path = public, nearer, pg_catalog',
            current_database());
    END $$";

#[tokio::test]
async fn no_draft_reads_the_catalog_by_what_another_role_left_on_the_apps_path() {
    let mut lab = Lab::new().await;
    lab.execute(PARCELS).await;
    lab.execute(CATALOG_TRAPS).await;
    let new = [Answer::New("region".into())];
    let outcome = drafted(lab.scratch(), &[Region::info()], "drafted", &new, &[]).await;
    let Ok(Outcome::Drafted { .. }) = outcome else {
        panic!("a draft: {outcome:?}");
    };
}
