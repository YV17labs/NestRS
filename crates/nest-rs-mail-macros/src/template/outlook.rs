//! What Outlook for Windows, which draws a mail as Word draws a page, is told beside HTML:
//! it pads the cells of a table and nothing else (caniemail.com, `css-padding`).

use super::css::Style;
use super::html::{Element, Node};

/// Tell it each padded block and each padded link of `nodes`.
pub(crate) fn tell(nodes: &mut Vec<Node>) {
    for node in std::mem::take(nodes) {
        let mut node = node;
        node.runs().into_iter().for_each(tell);
        match node {
            Node::Element(element) if element.name == "div" && pads(&element.style) => {
                nodes.extend(cell(element));
            }
            Node::Element(element) if element.name == "a" && pads(&element.style) => {
                nodes.push(Node::Element(spaced(element)));
            }
            node => nodes.push(node),
        }
    }
}

fn pads(style: &Style) -> bool {
    padding(style) != [0; 4]
}

/// `block` as a table of one cell, which every client draws alike.
fn cell(mut block: Element) -> [Node; 3] {
    let is_around = |it: &str| it.starts_with("margin") || matches!(it, "width" | "max-width");
    let around = block.style.split(is_around).said();
    block.name = "td".to_owned();
    [
        Node::Raw(format!(
            "<table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" \
             border=\"0\"{around}><tr>"
        )),
        Node::Element(block),
        Node::Raw("</tr></table>".to_owned()),
    ]
}

/// `link`, a button, with its padding said again in spaces Word stretches.
fn spaced(mut link: Element) -> Element {
    let [top, right, bottom, left] = padding(&link.style);
    // A hair space is two pixels wide, and Word stretches one five times at most.
    let space = |width: u32, raised: u32| {
        let count = width.div_ceil(10).max(1);
        Node::Raw(format!(
            "<!--[if mso]><i style=\"mso-font-width:{}%;mso-text-raise:{}pt\" hidden>{}</i>\
             <![endif]-->",
            width * 50 / count,
            raised * 3 / 4,
            "&#8202;".repeat(count as usize)
        ))
    };
    if let Some(words) = &mut link.children {
        words.insert(0, space(left, top + bottom));
        words.push(space(right, 0));
    }
    link.style.set("mso-padding-alt", "0");
    link.style
        .set("mso-text-raise", format!("{}pt", bottom * 3 / 4));
    link
}

/// The pixels `style` pads each side with, from the top and round.
fn padding(style: &Style) -> [u32; 4] {
    let mut sides = [0; 4];
    for (property, value) in style.iter() {
        let said = value
            .split_whitespace()
            .map(|it| it.trim_end_matches("px").parse());
        let said: Vec<u32> = said.map(|it| it.unwrap_or(0)).collect();
        let side = |at: usize| said.get(at).copied();
        match property {
            "padding" => {
                let top = side(0).unwrap_or(0);
                let right = side(1).unwrap_or(top);
                sides = [top, right, side(2).unwrap_or(top), side(3).unwrap_or(right)];
            }
            "padding-top" => sides[0] = side(0).unwrap_or(0),
            "padding-right" => sides[1] = side(0).unwrap_or(0),
            "padding-bottom" => sides[2] = side(0).unwrap_or(0),
            "padding-left" => sides[3] = side(0).unwrap_or(0),
            _ => {}
        }
    }
    sides
}
