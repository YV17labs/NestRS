//! The `#[expose(...)]` over an entity's `Model`, read with `syn` as the compiler reads
//! it — written plainly or by a path, in every build or, as an entry of a `#[cfg_attr]`,
//! in one — and flagged for GraphQL at the bytes it stands at, so what is written around
//! it and inside it stays the developer's.

use std::ops::Range;

use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::{Ident, Item, Lit, LitBool, LitStr, Meta, MetaList, Path, Token, parenthesized, token};

/// Whether `path` names the attribute: imported, or written out
/// (`nest_rs::seaorm::expose`).
pub(crate) fn names_expose(path: &Path) -> bool {
    path.segments
        .last()
        .is_some_and(|last| last.ident == "expose")
}

/// What [`flag`] finds over an entity's `Model`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Exposure {
    /// No `#[expose(...)]`.
    Absent,
    /// `graphql` in one build and not in another: which has a GraphQL object is the
    /// developer's line.
    InPart,
    /// `graphql` in every build already.
    Whole,
    /// `graphql` in none: the source, once every build names it.
    Flagged(String),
}

/// Turn on `#[expose(graphql)]` over the `Model` of `source`, so a resolver can name the
/// entity as its output type, and name `service` beside it, the path its dataloaders are
/// emitted on, where the attribute names none.
pub(crate) fn flag(source: &str, service: &str) -> syn::Result<Exposure> {
    // `parse_file` cuts a byte order mark off first, which shifts every byte read here.
    let file: syn::File = syn::parse_str(source)?;
    let mut headers = Vec::new();
    for item in &file.items {
        if let Item::Struct(model) = item
            && model.ident == "Model"
        {
            for attribute in &model.attrs {
                read(&attribute.meta, &mut headers)?;
            }
        }
    }
    let graphql = headers
        .iter()
        .filter(|header| header.position("graphql").is_some())
        .count();
    Ok(match graphql {
        _ if headers.is_empty() => Exposure::Absent,
        0 => Exposure::Flagged(flag_each(source, &headers, service)),
        _ if graphql == headers.len() => Exposure::Whole,
        _ => Exposure::InPart,
    })
}

/// `source` with each of `headers` flagged where it stands.
fn flag_each(source: &str, headers: &[Header], service: &str) -> String {
    let mut flagged = String::with_capacity(source.len());
    let mut from = 0;
    for header in headers {
        flagged.push_str(&source[from..header.inner.start]);
        flagged.push_str(&header.flagged(source, service));
        from = header.inner.end;
    }
    flagged.push_str(&source[from..]);
    flagged
}

/// Each `expose(...)` of `meta` into `headers`: itself, or those among a `cfg_attr`'s
/// entries, at any depth.
fn read(meta: &Meta, headers: &mut Vec<Header>) -> syn::Result<()> {
    match meta {
        Meta::List(list) if names_expose(&list.path) => headers.push(Header::of(list)?),
        Meta::List(list) if list.path.is_ident("cfg_attr") => {
            for entry in list.parse_args_with(entries)? {
                read(&entry, headers)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// What a `#[cfg_attr]` writes past its condition.
fn entries(input: ParseStream<'_>) -> syn::Result<Punctuated<Meta, Token![,]>> {
    condition(input)?;
    input.parse::<Token![,]>()?;
    Punctuated::parse_terminated(input)
}

/// Read past one condition, as rustc spells them: a list stands after its own predicates
/// alone, so an entry a parenthesis closes in too late is refused, never read as one of
/// them. No `Meta` reads it: `true` is no path, and a `Meta`'s value is any expression.
fn condition(input: ParseStream<'_>) -> syn::Result<()> {
    if input.parse::<Option<LitBool>>()?.is_some() {
        return Ok(());
    }
    let name: Ident = input.parse()?;
    if input.peek(Token![=]) {
        return assigned_text(input);
    }
    if !input.peek(token::Paren) {
        return Ok(());
    }
    let list;
    parenthesized!(list in input);
    let predicate = name.unraw().to_string();
    match predicate.as_str() {
        "all" | "any" => list.parse_terminated(condition, Token![,]).map(drop),
        "not" => alone(&list, &predicate, condition),
        "target" => list
            .parse_terminated(
                |pair| {
                    pair.parse::<Ident>()?;
                    assigned_text(pair)
                },
                Token![,],
            )
            .map(drop),
        "version" => alone(&list, &predicate, text),
        _ => Err(syn::Error::new(
            name.span(),
            format!(
                "`{predicate}(…)` stands inside the condition of the `#[cfg_attr]`, where a list \
                 follows `all`, `any`, `not`, `target` or `version` alone"
            ),
        )),
    }
}

/// Read past the one argument `predicate` takes.
fn alone(
    list: ParseStream<'_>,
    predicate: &str,
    argument: fn(ParseStream<'_>) -> syn::Result<()>,
) -> syn::Result<()> {
    argument(list)?;
    list.parse::<Option<Token![,]>>()?;
    if list.is_empty() {
        Ok(())
    } else {
        Err(list.error(format!(
            "expected the `)` closing `{predicate}(…)`, which takes one argument"
        )))
    }
}

/// Read past a condition's `= "value"`.
fn assigned_text(input: ParseStream<'_>) -> syn::Result<()> {
    input.parse::<Token![=]>()?;
    text(input)
}

/// Read past a string, whose suffix `syn` keeps and rustc refuses.
fn text(input: ParseStream<'_>) -> syn::Result<()> {
    let text: LitStr = input.parse()?;
    if text.suffix().is_empty() {
        Ok(())
    } else {
        Err(syn::Error::new(text.span(), "a string takes no suffix"))
    }
}

/// An argument's key, its value read past: a literal, or the path `service` takes, whose
/// generics may hold a comma of their own.
fn argument(input: ParseStream<'_>) -> syn::Result<Ident> {
    let key = input.call(Ident::parse_any)?;
    let assigned = input.parse::<Option<Token![=]>>()?.is_some();
    if assigned && input.parse::<Option<Lit>>()?.is_none() {
        input.parse::<Path>()?;
    }
    Ok(key)
}

/// One `#[expose(...)]`, by the bytes it stands at.
struct Header {
    /// What stands between its parentheses.
    inner: Range<usize>,
    /// Each argument: its key, and its text up to the comma closing it, the comments
    /// beside it included.
    arguments: Vec<(Ident, Range<usize>)>,
    /// What follows the last comma: a comment, or nothing.
    rest: Range<usize>,
}

impl Header {
    fn of(list: &MetaList) -> syn::Result<Self> {
        let written = list.parse_args_with(|input: ParseStream<'_>| {
            input.parse_terminated(argument, Token![,])
        })?;
        let parentheses = list.delimiter.span();
        let inner = parentheses.open().byte_range().end..parentheses.close().byte_range().start;
        let mut from = inner.start;
        let mut arguments = Vec::new();
        for pair in written.into_pairs() {
            let (key, comma) = pair.into_tuple();
            let comma = comma.map_or(inner.end..inner.end, |comma| comma.span.byte_range());
            arguments.push((key, from..comma.start));
            from = comma.end;
        }
        Ok(Self {
            arguments,
            rest: from..inner.end,
            inner,
        })
    }

    /// Where `key` stands among its arguments, when it is written.
    fn position(&self, key: &str) -> Option<usize> {
        self.arguments.iter().position(|(named, _)| named == key)
    }

    /// What stands between its parentheses in `source`, once it names `graphql` and,
    /// where it names none, the `service` its dataloaders are emitted on.
    fn flagged(&self, source: &str, service: &str) -> String {
        let names_service = self.position("service").is_some();
        let mut added = vec!["graphql".to_string()];
        if !names_service {
            added.insert(0, format!("service = {service}"));
        }
        let written = &source[self.inner.clone()];
        match written.split_once('\n') {
            // rustfmt leaves this attribute as written and refuses a trailing
            // space, so each argument takes a line of its own.
            Some((opening, lines)) if opening.trim().is_empty() => {
                let indent: String = lines
                    .chars()
                    .take_while(|c| c.is_whitespace() && *c != '\n')
                    .collect();
                let opened: String = added.iter().map(|a| format!("{indent}{a},\n")).collect();
                format!("{opening}\n{opened}{lines}")
            }
            None if !names_service => {
                // Inside a `#[cfg_attr]` it may open on an indented line of its own.
                let before = &source[..self.inner.start];
                let line = before.rsplit('\n').next().unwrap_or(before);
                let margin = &line[..line.len() - line.trim_start().len()];
                let mut lines: Vec<String> = self
                    .arguments
                    .iter()
                    .map(|(_, text)| format!("{},", source[text.clone()].trim()))
                    .collect();
                let after_name = self.position("name").map_or(0, |name| name + 1);
                lines.splice(
                    after_name..after_name,
                    added.iter().map(|a| format!("{a},")),
                );
                lines.push(source[self.rest.clone()].trim().to_string());
                let opened: String = lines
                    .iter()
                    .filter(|line| !line.is_empty())
                    .map(|line| format!("{margin}    {line}\n"))
                    .collect();
                format!("\n{opened}{margin}")
            }
            _ => format!("{}, {written}", added.join(", ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `source` as `g graphql posts` reads it.
    fn over_posts(source: &str) -> Exposure {
        flag(source, "crate::posts::PostsService").expect("the source parses")
    }

    /// `source` is rewritten as `flagged`, which then needs nothing.
    fn assert_flagged(source: &str, flagged: &str) {
        assert_eq!(
            over_posts(source),
            Exposure::Flagged(flagged.to_owned()),
            "{source}"
        );
        assert_eq!(over_posts(flagged), Exposure::Whole, "{flagged}");
    }

    #[test]
    fn the_model_s_header_is_flagged_and_no_field_s() {
        assert_flagged(
            "use nest_rs::seaorm::expose;\n\n#[expose(name = \"Post\", service = super::service::PostsService)]\n#[sea_orm::model]\npub struct Model {\n    #[expose(input(create, update))]\n    pub name: String,\n}\n",
            "use nest_rs::seaorm::expose;\n\n#[expose(graphql, name = \"Post\", service = super::service::PostsService)]\n#[sea_orm::model]\npub struct Model {\n    #[expose(input(create, update))]\n    pub name: String,\n}\n",
        );
    }

    #[test]
    fn the_generated_entity_is_opened_one_argument_per_line() {
        let source = crate::scaffold::Renderer::new(&crate::naming::Names::parse("posts"))
            .with(
                "columns",
                crate::column::fields(&[crate::column::Column::placeholder()]),
            )
            .render(crate::templates::entity::ENTITY);
        let flagged = source.replace(
            "#[expose(name = \"Post\", soft_delete, timestamps)]\n",
            "#[expose(\n    name = \"Post\",\n    service = crate::posts::PostsService,\n    graphql,\n    soft_delete,\n    timestamps,\n)]\n",
        );
        assert_flagged(&source, &flagged);
    }

    #[test]
    fn a_header_naming_the_flag_is_whole() {
        for source in [
            "#[expose(\n    name = \"User\",\n    service = super::service::UsersService,\n    graphql,\n)]\npub struct Model;\n",
            "#[expose(\n    name = \"User\",\n    graphql\n)]\npub struct Model;\n",
            "#[expose(name = \"User\", graphql)]\npub struct Model;\n",
            "#[expose(name = \"User\", service = UsersService::<fn() -> u8>, graphql)]\npub struct Model;\n",
            "#[cfg_attr(unix, expose(name = \"Post\", graphql))]\n#[cfg_attr(not(unix), expose(graphql))]\npub struct Model;\n",
        ] {
            assert_eq!(over_posts(source), Exposure::Whole, "{source}");
        }
    }

    #[test]
    fn the_word_inside_a_path_a_value_or_a_comment_is_no_key() {
        for (source, flagged) in [
            (
                "#[expose(\n    name = \"Post\",\n    service = super::graphql::PostsService,\n)]\npub struct Model;\n",
                "#[expose(\n    graphql,\n    name = \"Post\",\n    service = super::graphql::PostsService,\n)]\npub struct Model;\n",
            ),
            (
                "#[expose(name = \"Post\", service = PostsService::<Reads, graphql::Writes>)]\npub struct Model;\n",
                "#[expose(graphql, name = \"Post\", service = PostsService::<Reads, graphql::Writes>)]\npub struct Model;\n",
            ),
            (
                "#[expose(name = \"Post\", service = PostsService<Reads, graphql::Writes>)]\npub struct Model;\n",
                "#[expose(graphql, name = \"Post\", service = PostsService<Reads, graphql::Writes>)]\npub struct Model;\n",
            ),
            (
                "#[expose(name = \"Post\", service = PostsService::<fn(Reads) -> Writes, graphql::Sink>)]\npub struct Model;\n",
                "#[expose(graphql, name = \"Post\", service = PostsService::<fn(Reads) -> Writes, graphql::Sink>)]\npub struct Model;\n",
            ),
            (
                "#[expose(\n    // http today, graphql later (see #[expose(graphql)])]\n    name = \"Post\",\n)]\npub struct Model;\n",
                "#[expose(\n    service = crate::posts::PostsService,\n    graphql,\n    // http today, graphql later (see #[expose(graphql)])]\n    name = \"Post\",\n)]\npub struct Model;\n",
            ),
            (
                "#[expose(name = \"Post\")] // no graphql, yet\npub struct Model;\n",
                "#[expose(\n    name = \"Post\",\n    service = crate::posts::PostsService,\n    graphql,\n)] // no graphql, yet\npub struct Model;\n",
            ),
        ] {
            assert_flagged(source, flagged);
        }
    }

    #[test]
    fn the_two_keys_follow_the_name_wherever_it_stands() {
        assert_flagged(
            "#[expose(soft_delete, name = \"Post\", timestamps)]\npub struct Model;\n",
            "#[expose(\n    soft_delete,\n    name = \"Post\",\n    service = crate::posts::PostsService,\n    graphql,\n    timestamps,\n)]\npub struct Model;\n",
        );
    }

    #[test]
    fn opening_a_line_keeps_every_comment_written_in_it() {
        for (source, flagged) in [
            (
                "#[expose(name = \"Post\", soft_delete, /* timestamps: once the column exists */)]\npub struct Model;\n",
                "#[expose(\n    name = \"Post\",\n    service = crate::posts::PostsService,\n    graphql,\n    soft_delete,\n    /* timestamps: once the column exists */\n)]\npub struct Model;\n",
            ),
            (
                "#[expose(/* on the wire */ name = \"Post\" /* its DTO */, soft_delete /* for now */)]\npub struct Model;\n",
                "#[expose(\n    /* on the wire */ name = \"Post\" /* its DTO */,\n    service = crate::posts::PostsService,\n    graphql,\n    soft_delete /* for now */,\n)]\npub struct Model;\n",
            ),
            (
                "#[expose(name = \"Post\", soft_delete, )]\npub struct Model;\n",
                "#[expose(\n    name = \"Post\",\n    service = crate::posts::PostsService,\n    graphql,\n    soft_delete,\n)]\npub struct Model;\n",
            ),
        ] {
            assert_flagged(source, flagged);
        }
    }

    #[test]
    fn the_header_of_every_build_is_flagged() {
        for (source, flagged) in [
            (
                "#[cfg_attr(\n    feature = \"archive\",\n    expose(name = \"Post\", soft_delete)\n)]\n#[cfg_attr(not(feature = \"archive\"), expose(name = \"Post\"))]\npub struct Model;\n",
                "#[cfg_attr(\n    feature = \"archive\",\n    expose(\n        name = \"Post\",\n        service = crate::posts::PostsService,\n        graphql,\n        soft_delete,\n    )\n)]\n#[cfg_attr(not(feature = \"archive\"), expose(\n    name = \"Post\",\n    service = crate::posts::PostsService,\n    graphql,\n))]\npub struct Model;\n",
            ),
            (
                "#[cfg_attr(unix, cfg_attr(feature = \"archive\", derive(Debug), expose(\n    name = \"Post\",\n)))]\npub struct Model;\n",
                "#[cfg_attr(unix, cfg_attr(feature = \"archive\", derive(Debug), expose(\n    service = crate::posts::PostsService,\n    graphql,\n    name = \"Post\",\n)))]\npub struct Model;\n",
            ),
            (
                "#[nest_rs::seaorm::expose(name = \"Post\", service = PostsService)]\npub struct Model;\n",
                "#[nest_rs::seaorm::expose(graphql, name = \"Post\", service = PostsService)]\npub struct Model;\n",
            ),
            (
                "#[cfg_attr(unix, expose(name = \"Post\", service = PostsService))]\n#[cfg_attr(not(unix), expose(name = \"Post\"))]\npub struct Model;\n",
                "#[cfg_attr(unix, expose(graphql, name = \"Post\", service = PostsService))]\n#[cfg_attr(not(unix), expose(\n    name = \"Post\",\n    service = crate::posts::PostsService,\n    graphql,\n))]\npub struct Model;\n",
            ),
            (
                "#[nest_rs::seaorm::expose(name = \"Post\")]\npub struct Model;\n",
                "#[nest_rs::seaorm::expose(\n    name = \"Post\",\n    service = crate::posts::PostsService,\n    graphql,\n)]\npub struct Model;\n",
            ),
            (
                "#[cfg_attr(true, expose(name = \"Post\", service = PostsService))]\npub struct Model;\n",
                "#[cfg_attr(true, expose(graphql, name = \"Post\", service = PostsService))]\npub struct Model;\n",
            ),
            (
                "#[cfg(unix)]\n#[expose(name = \"Post\", service = PostsService)]\npub struct Model;\n\n#[cfg(not(unix))]\n#[expose(name = \"Post\", service = PostsService)]\npub struct Model;\n",
                "#[cfg(unix)]\n#[expose(graphql, name = \"Post\", service = PostsService)]\npub struct Model;\n\n#[cfg(not(unix))]\n#[expose(graphql, name = \"Post\", service = PostsService)]\npub struct Model;\n",
            ),
        ] {
            assert_flagged(source, flagged);
        }
    }

    #[test]
    fn a_header_under_any_condition_rustc_reads_is_flagged() {
        for condition in [
            "true",
            "unix",
            "feature = \"api\"",
            "all()",
            "all(unix, not(feature = \"api\"), any(true, test,),)",
            "not(unix,)",
            "r#not(r#unix)",
            "any(not, all = \"x\", target, version)",
            "target()",
            "target(os = \"linux\", arch = \"x86_64\",)",
            "version(\"1.90\",)",
        ] {
            assert_flagged(
                &format!(
                    "#[cfg_attr({condition}, expose(service = PostsService),)]\npub struct Model;\n"
                ),
                &format!(
                    "#[cfg_attr({condition}, expose(graphql, service = PostsService),)]\npub struct Model;\n"
                ),
            );
        }
    }

    #[test]
    fn a_cfg_attr_that_does_not_parse_is_refused_at_the_line_it_stops_at() {
        for (attribute, line) in [
            (
                "#[cfg_attr(\n    feature = \"api\"\n    expose(name = \"Post\"),\n)]",
                3,
            ),
            (
                "#[cfg_attr(unix expose(name = \"Post\"), derive(Debug))]",
                1,
            ),
            ("#[cfg_attr(, expose(name = \"Post\"))]", 1),
            ("#[cfg_attr(\"unix\", expose(name = \"Post\"))]", 1),
            (
                "#[cfg_attr(\n    feature = api,\n    expose(name = \"Post\"),\n)]",
                2,
            ),
            (
                "#[cfg_attr(\n    all(\n        unix\n        test,\n    ),\n    expose(name = \"Post\"),\n)]",
                4,
            ),
            (
                "#[cfg_attr(\n    unix,\n    cfg_attr(test expose(name = \"Post\"), derive(Debug)),\n)]",
                3,
            ),
            (
                "#[cfg_attr(unix, expose(name = \"Post\") derive(Debug))]",
                1,
            ),
            ("#[cfg_attr(\n    unix\n)]", 3),
            (
                "#[cfg_attr(\n    not(feature = \"api\",\n    expose(name = \"Post\", soft_delete, timestamps)),\n)]",
                3,
            ),
            (
                "#[cfg_attr(\n    not(unix,\n    expose(name = \"Post\"))\n)]",
                3,
            ),
            (
                "#[cfg_attr(\n    all(unix,\n    expose(name = \"Post\")),\n)]",
                3,
            ),
            (
                "#[cfg_attr(\n    any(unix, not(test,\n    expose(soft_delete))),\n)]",
                3,
            ),
            (
                "#[cfg_attr(\n    target(os = \"linux\",\n    expose(name = \"Post\")),\n)]",
                3,
            ),
            (
                "#[cfg_attr(\n    version(\"1.90\",\n    expose(name = \"Post\")),\n)]",
                3,
            ),
            ("#[cfg_attr(expose(soft_delete),)]", 1),
            ("#[cfg_attr(unix(), expose(name = \"Post\"))]", 1),
            ("#[cfg_attr(not(), expose(name = \"Post\"))]", 1),
            ("#[cfg_attr(not(unix, test), expose(name = \"Post\"))]", 1),
            ("#[cfg_attr(target(unix), expose(name = \"Post\"))]", 1),
            ("#[cfg_attr(version(), expose(name = \"Post\"))]", 1),
            ("#[cfg_attr(cfg::unix, expose(name = \"Post\"))]", 1),
            (
                "#[cfg_attr(feature = \"api\"x, expose(name = \"Post\"))]",
                1,
            ),
        ] {
            let source = format!(
                "{attribute}\n#[cfg_attr(not(unix), expose(name = \"Post\"))]\npub struct Model;\n"
            );
            let refused = flag(&source, "crate::posts::PostsService")
                .expect_err(&format!("rustc refuses {attribute}"));
            assert_eq!(refused.span().start().line, line, "{attribute}: {refused}");
        }
    }

    #[test]
    fn a_condition_closed_in_the_wrong_place_is_told_what_stands_there() {
        for (attribute, sentence) in [
            (
                "#[cfg_attr(all(unix, expose(name = \"Post\")))]",
                "`expose(…)` stands inside the condition of the `#[cfg_attr]`, where a list \
                 follows `all`, `any`, `not`, `target` or `version` alone",
            ),
            (
                "#[cfg_attr(not(unix expose(name = \"Post\")), derive(Debug))]",
                "expected the `)` closing `not(…)`, which takes one argument",
            ),
            (
                "#[cfg_attr(version(\"1.90\", \"1.91\"), expose(name = \"Post\"))]",
                "expected the `)` closing `version(…)`, which takes one argument",
            ),
        ] {
            let refused = flag(
                &format!("{attribute}\npub struct Model;\n"),
                "crate::posts::PostsService",
            )
            .expect_err(attribute);
            assert_eq!(refused.to_string(), sentence, "{attribute}");
        }
    }

    #[test]
    fn a_flag_in_one_build_alone_is_in_part() {
        for source in [
            "#[cfg_attr(not(feature = \"graphql\"), expose(name = \"Post\"))]\n#[cfg_attr(feature = \"graphql\", expose(name = \"Post\", graphql))]\npub struct Model;\n",
            "#[cfg(unix)]\n#[expose(name = \"Post\", graphql)]\npub struct Model;\n\n#[cfg(not(unix))]\n#[expose(name = \"Post\")]\npub struct Model;\n",
        ] {
            assert_eq!(over_posts(source), Exposure::InPart, "{source}");
        }
    }

    #[test]
    fn a_model_with_no_header_is_absent() {
        for source in [
            "pub struct Model;\n",
            "#[cfg_attr(feature = \"graphql\", derive(Debug))]\npub struct Model;\n",
            "#[expose(name = \"Draft\")]\npub struct Draft;\n\npub struct Model;\n",
            "pub struct Model {\n    #[expose(input(create))]\n    pub title: String,\n}\n",
        ] {
            assert_eq!(over_posts(source), Exposure::Absent, "{source}");
        }
    }

    #[test]
    fn a_header_over_another_item_decides_nothing() {
        assert_flagged(
            "#[expose(name = \"Draft\", graphql)]\npub struct Draft;\n\n#[expose(name = \"Post\", service = PostsService)]\npub struct Model;\n",
            "#[expose(name = \"Draft\", graphql)]\npub struct Draft;\n\n#[expose(graphql, name = \"Post\", service = PostsService)]\npub struct Model;\n",
        );
    }

    #[test]
    fn the_bytes_are_the_source_s_past_a_mark_and_a_wide_character() {
        assert_flagged(
            "\u{feff}// A post’s wire type — café\n#[expose(name = \"Post\", service = PostsService)]\npub struct Model;\n",
            "\u{feff}// A post’s wire type — café\n#[expose(graphql, name = \"Post\", service = PostsService)]\npub struct Model;\n",
        );
    }
}
