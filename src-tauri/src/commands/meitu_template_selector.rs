use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};

const MEITU: &str = "com.mt.mtxx.mtxx";
const CAROUSEL: &str = "com.mt.mtxx.mtxx:id/BF\x60";
const TITLE: &str = "com.mt.mtxx.mtxx:id/Bxv";
const APPLIED_OVERLAY: &str = "com.mt.mtxx.mtxx:id/aK";

#[derive(Debug, PartialEq, Eq)]
pub enum MatchError {
    InvalidName,
    InvalidHierarchy,
    UnsupportedLayout,
    Missing,
    Ambiguous,
    UnsafeCard,
    UnsafeControl(Box<RejectedControl>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct TemplateCard {
    pub bounds: [i32; 4],
    pub applied: bool,
}

#[derive(Default)]
struct Node {
    parent: Option<usize>,
    package: String,
    class: String,
    id: String,
    text: String,
    desc: String,
    bounds: Option<[i32; 4]>,
    enabled: bool,
    clickable: bool,
    hidden: bool,
}

fn bounds(raw: &str) -> Option<[i32; 4]> {
    let pair = |s: &str| {
        let (x, y) = s.split_once(',')?;
        Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?))
    };
    let (a, b) = raw.strip_prefix('[')?.strip_suffix(']')?.split_once("][")?;
    let (l, t) = pair(a)?;
    let (r, b) = pair(b)?;
    (l >= 0 && t >= 0 && l < r && t < b).then_some([l, t, r, b])
}

fn contains([l, t, r, b]: [i32; 4], [x, y, w, h]: [i32; 4]) -> bool {
    l <= x && t <= y && r >= w && b >= h
}

fn read_node(event: &BytesStart<'_>, parent: Option<usize>) -> Result<Node, MatchError> {
    let mut node = Node {
        parent,
        ..Node::default()
    };
    for attr in event.attributes() {
        let attr = attr.map_err(|_| MatchError::InvalidHierarchy)?;
        let value = attr
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| MatchError::InvalidHierarchy)?;
        match attr.key.as_ref() {
            "package" => node.package = value.into_owned(),
            "class" => node.class = value.into_owned(),
            "resource-id" => node.id = value.into_owned(),
            "text" => node.text = value.into_owned(),
            "content-desc" => node.desc = value.into_owned(),
            "bounds" => node.bounds = bounds(&value),
            "enabled" => node.enabled = value == "true",
            "clickable" => node.clickable = value == "true",
            "visible-to-user" => node.hidden = value == "false",
            _ => {}
        }
    }
    Ok(node)
}

fn parse(xml: &str) -> Result<Vec<Node>, MatchError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut nodes = Vec::new();
    let mut parents = Vec::new();
    let (mut open, mut closed) = (false, false);
    loop {
        match reader
            .read_event()
            .map_err(|_| MatchError::InvalidHierarchy)?
        {
            Event::Start(event) if event.name().as_ref() == "hierarchy" && !open && !closed => {
                open = true;
            }
            event @ (Event::Start(_) | Event::Empty(_)) if open && !closed => {
                let (node, nested) = match event {
                    Event::Start(node) => (node, true),
                    Event::Empty(node) => (node, false),
                    _ => unreachable!(),
                };
                if node.name().as_ref() != "node" || parents.len() >= 128 || nodes.len() >= 8192 {
                    return Err(MatchError::InvalidHierarchy);
                }
                let index = nodes.len();
                nodes.push(read_node(&node, parents.last().copied())?);
                if nested {
                    parents.push(index);
                }
            }
            Event::End(event) if event.name().as_ref() == "node" && parents.pop().is_some() => {}
            Event::End(event)
                if event.name().as_ref() == "hierarchy"
                    && open
                    && !closed
                    && parents.is_empty() =>
            {
                closed = true;
            }
            Event::Decl(_) if !open => {}
            Event::Eof if closed => return Ok(nodes),
            _ => return Err(MatchError::InvalidHierarchy),
        }
    }
}

fn ancestors(nodes: &[Node], index: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(nodes[index].parent, |&i| nodes[i].parent)
}

/// Profile/display freshness and full-carousel uniqueness belong to the caller.
/// This matcher only checks the supported layout of a single hierarchy sample.
pub fn find_template_card(xml: &str, exact_title: &str) -> Result<TemplateCard, MatchError> {
    if exact_title.trim().is_empty() {
        return Err(MatchError::InvalidName);
    }
    let nodes = parse(xml)?;
    let mut carousels = nodes.iter().enumerate().filter(|(_, n)| {
        n.package == MEITU && n.id == CAROUSEL && n.class.ends_with(".RecyclerView")
    });
    let (carousel, viewport) = carousels.next().ok_or(MatchError::UnsupportedLayout)?;
    if carousels.next().is_some() || !viewport.enabled || viewport.hidden {
        return Err(MatchError::UnsupportedLayout);
    }
    let viewport = viewport.bounds.ok_or(MatchError::UnsupportedLayout)?;

    let mut names = nodes.iter().enumerate().filter(|(index, n)| {
        n.package == MEITU
            && n.id == TITLE
            && n.class == "android.widget.TextView"
            && n.text == exact_title
            && ancestors(&nodes, *index).any(|p| p == carousel)
    });
    let (label, name) = names.next().ok_or(MatchError::Missing)?;
    if names.next().is_some() {
        return Err(MatchError::Ambiguous);
    }
    let mut path = ancestors(&nodes, label).take_while(|&p| p != carousel);
    let card = path
        .find(|&p| nodes[p].clickable)
        .ok_or(MatchError::UnsafeCard)?;
    let candidate = &nodes[card];
    let card_bounds = candidate.bounds.ok_or(MatchError::UnsafeCard)?;
    if candidate.package != MEITU
        || !contains(viewport, card_bounds)
        || !name.bounds.is_some_and(|b| contains(card_bounds, b))
        || std::iter::once(label)
            .chain(ancestors(&nodes, label).take_while(|&p| p != carousel))
            .any(|p| nodes[p].package != MEITU || !nodes[p].enabled || nodes[p].hidden)
    {
        return Err(MatchError::UnsafeCard);
    }

    let mut markers = nodes.iter().enumerate().filter(|(index, marker)| {
        marker.package == MEITU
            && marker.id == APPLIED_OVERLAY
            && marker.class == "android.widget.ImageView"
            && ancestors(&nodes, *index).find(|&p| nodes[p].clickable) == Some(card)
    });
    let applied = markers.next().is_some_and(|(index, marker)| {
        marker.bounds == Some(card_bounds)
            && !marker.hidden
            && !ancestors(&nodes, index)
                .take_while(|&p| p != card)
                .any(|p| nodes[p].hidden)
    }) && markers.next().is_none();
    Ok(TemplateCard {
        bounds: card_bounds,
        applied,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct Control {
    pub bounds: [i32; 4],
    pub tap: [i32; 2],
}

#[derive(Debug, PartialEq, Eq)]
pub struct RejectedControl {
    pub name: String,
    pub reason: &'static str,
    pub label: Option<[i32; 4]>,
    pub control: Option<[i32; 4]>,
    pub viewport: Option<[i32; 4]>,
    pub frame: [i32; 4],
}

fn visible_viewport(nodes: &[Node], index: usize, frame: [i32; 4]) -> Option<[i32; 4]> {
    let mut visible = frame;
    for ancestor in ancestors(nodes, index)
        .map(|p| &nodes[p])
        .filter(|node| node.class.ends_with("ScrollView") || node.class.ends_with(".RecyclerView"))
    {
        if ancestor.package != MEITU || !ancestor.enabled || ancestor.hidden {
            return None;
        }
        let [l, t, r, b] = ancestor.bounds?;
        visible = [
            visible[0].max(l),
            visible[1].max(t),
            visible[2].min(r),
            visible[3].min(b),
        ];
        if visible[0] >= visible[2] || visible[1] >= visible[3] {
            return None;
        }
    }
    Some(visible)
}

fn lower_band(frame: [i32; 4], bounds: [i32; 4]) -> bool {
    bounds[1] >= frame[1] + (frame[3] - frame[1]) * 3 / 5
}

fn control_name<'a>(node: &Node, labels: &[&'a str]) -> Option<&'a str> {
    labels
        .iter()
        .copied()
        .find(|&label| node.text == label || node.desc == label)
}

/// Meitu's lower toolbar has a different red entry in each direction.
/// Require the Editor control and an independent marker seen in retouch.
pub fn is_retouch_toolbar(xml: &str, frame: [i32; 4]) -> Result<bool, MatchError> {
    let nodes = parse(xml)?;
    let has = |labels: &[&str]| {
        nodes.iter().enumerate().any(|(index, node)| {
            node.package == MEITU
                && node.enabled
                && !node.hidden
                && control_name(node, labels).is_some()
                && node.bounds.is_some_and(|rect| {
                    lower_band(frame, rect)
                        && visible_viewport(&nodes, index, frame).is_some_and(|v| contains(v, rect))
                })
        })
    };
    let retouch = has(&["Редактор", "Editor"]) && has(&["Зубы", "Teeth", "Макияж", "Makeup"]);
    if retouch && has(&["Ретушь", "Retouch"]) {
        return Err(MatchError::Ambiguous);
    }
    Ok(retouch)
}

/// Resolve the exact visible label to its nearest enabled clickable ancestor.
/// Only the label's verified interior may be tapped; the ancestor's raw center
/// can land offscreen on a horizontally clipped toolbar entry.
pub fn find_control(xml: &str, labels: &[&str], frame: [i32; 4]) -> Result<Control, MatchError> {
    let nodes = parse(xml)?;
    let [fl, ft, fr, fb] = frame;
    let mut matched = None;
    for (index, label) in nodes.iter().enumerate().filter(|(_, n)| n.package == MEITU) {
        let Some(name) = control_name(label, labels) else {
            continue;
        };
        let viewport = visible_viewport(&nodes, index, frame);
        let reject = |reason, control| {
            MatchError::UnsafeControl(Box::new(RejectedControl {
                name: name.into(),
                reason,
                label: label.bounds,
                control,
                viewport,
                frame,
            }))
        };
        let card = std::iter::once(index)
            .chain(ancestors(&nodes, index))
            .find(|&p| nodes[p].clickable)
            .ok_or_else(|| reject("no-clickable-ancestor", None))?;
        let control = &nodes[card];
        let bounds @ [l, t, r, b] = control
            .bounds
            .ok_or_else(|| reject("invalid-control-bounds", None))?;
        if matched.as_ref().is_some_and(|(node, _)| *node != card) {
            return Err(reject("ambiguous-control", Some(bounds)));
        }
        let available =
            viewport.ok_or_else(|| reject("no-visible-toolbar-viewport", Some(bounds)))?;
        let [x1, y1, x2, y2] = label
            .bounds
            .ok_or_else(|| reject("invalid-label-bounds", Some(bounds)))?;
        let label_bounds = [x1, y1, x2, y2];
        if r - l >= (fr - fl) / 2 || b - t >= (fb - ft) / 5 {
            return Err(reject("oversized-clickable-ancestor", Some(bounds)));
        }
        if !lower_band(frame, label_bounds) || !lower_band(frame, bounds) {
            return Err(reject("not-in-bottom-toolbar", Some(bounds)));
        }
        if !contains(available, label_bounds) || !contains(bounds, label_bounds) {
            return Err(reject("label-outside-viewport-or-control", Some(bounds)));
        }
        if std::iter::once(index)
            .chain(ancestors(&nodes, index))
            .take_while(|&p| p != card)
            .chain(std::iter::once(card))
            .any(|p| nodes[p].package != MEITU || !nodes[p].enabled || nodes[p].hidden)
        {
            return Err(reject("hidden-disabled-or-foreign-node", Some(bounds)));
        }
        let [x, y] = [x1 + (x2 - x1) / 2, y1 + (y2 - y1) / 2];
        if x <= x1 || x >= x2 || y <= y1 || y >= y2 {
            return Err(reject("label-has-no-interior-point", Some(bounds)));
        }
        matched = Some((
            card,
            Control {
                bounds,
                tap: [x, y],
            },
        ));
    }
    matched
        .map(|(_, control)| control)
        .ok_or(MatchError::Missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "Молочный тон";
    const BASE: [i32; 4] = [957, 985, 1012, 1053];

    fn node(kind: &str, id: &str, value: &str, rect: &str, flags: &str, children: &str) -> String {
        format!(
            r#"<node text="{value}" resource-id="{id}" class="{kind}" package="{MEITU}" content-desc="" {flags} bounds="{rect}">{children}</node>"#
        )
    }

    fn image(id: &str, rect: &str) -> String {
        node(
            "android.widget.ImageView",
            id,
            "",
            rect,
            r#"enabled="true" clickable="false""#,
            "",
        )
    }

    fn card(title: &str, x: i32, overlay: bool) -> String {
        let rect = format!("[{x},985][{},1053]", x + 55);
        let mut children = image("com.mt.mtxx.mtxx:id/B9}", &rect);
        children.push_str(&node(
            "android.widget.TextView",
            TITLE,
            title,
            &format!("[{},1034][{},1050]", x + 1, x + 51),
            r#"enabled="true" clickable="false" selected="false""#,
            "",
        ));
        if overlay {
            children.push_str(&image(APPLIED_OVERLAY, &rect));
        }
        node(
            "android.widget.FrameLayout",
            "",
            "",
            &rect,
            r#"enabled="true" clickable="true""#,
            &children,
        )
    }

    fn sample(children: &str) -> String {
        let carousel = node(
            "androidx.recyclerview.widget.RecyclerView",
            CAROUSEL,
            "",
            "[900,980][1200,1060]",
            r#"enabled="true" clickable="false""#,
            children,
        );
        let editor = node(
            "android.widget.FrameLayout",
            "",
            "",
            "[850,250][1230,1150]",
            r#"enabled="true" clickable="false""#,
            &carousel,
        );
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><hierarchy rotation="0">{editor}</hierarchy>"#
        )
    }

    #[test]
    fn exact_title_and_card_local_confirmation_survive_reordering() {
        let before = format!("{}{}", card(NAME, 957, false), card("тест", 1015, true));
        assert_eq!(
            find_template_card(&sample(&before), NAME),
            Ok(TemplateCard {
                bounds: BASE,
                applied: false
            })
        );
        let after = format!("{}{}", card("тест", 957, false), card(NAME, 1015, true));
        assert_eq!(
            find_template_card(&sample(&after), NAME),
            Ok(TemplateCard {
                bounds: [1015, 985, 1070, 1053],
                applied: true,
            })
        );
        let helper_style = sample(&card(NAME, 957, true))
            .replace(r#"<?xml version="1.0" encoding="UTF-8"?>"#, "")
            .replace(r#" rotation="0""#, "")
            .replace(r#" selected="false""#, "")
            .replace("><", ">\n<");
        assert_eq!(
            find_template_card(&helper_style, NAME),
            Ok(TemplateCard {
                bounds: BASE,
                applied: true
            })
        );
    }

    #[test]
    fn exact_name_is_never_replaced_by_prefix_or_truncated_label() {
        let xml = sample(&card("Молочный …", 957, true));
        assert_eq!(find_template_card(&xml, NAME), Err(MatchError::Missing));
        let xml = sample(&card("A &amp; B", 957, false));
        assert_eq!(find_template_card(&xml, "A & B").unwrap().bounds, BASE);
    }

    #[test]
    fn duplicates_and_incomplete_tree_fail_closed() {
        let duplicate = format!("{}{}", card(NAME, 957, true), card(NAME, 1015, false));
        assert_eq!(
            find_template_card(&sample(&duplicate), NAME),
            Err(MatchError::Ambiguous)
        );
        let xml = sample(&card(NAME, 957, false));
        assert_eq!(
            find_template_card(xml.trim_end_matches("</hierarchy>"), NAME),
            Err(MatchError::InvalidHierarchy)
        );
    }

    #[test]
    fn hidden_or_outside_card_cannot_be_tapped() {
        let hidden = card(NAME, 957, true).replace(
            r#"clickable="true""#,
            r#"clickable="true" visible-to-user="false""#,
        );
        assert_eq!(
            find_template_card(&sample(&hidden), NAME),
            Err(MatchError::UnsafeCard)
        );
        assert_eq!(
            find_template_card(&sample(&card(NAME, 1170, true)), NAME),
            Err(MatchError::UnsafeCard)
        );
    }

    #[test]
    fn wrong_overlay_bounds_do_not_confirm_card() {
        let xml = sample(&card(NAME, 957, true)).replace(r#"id/aK" class="android.widget.ImageView" package="com.mt.mtxx.mtxx" content-desc="" enabled="true" clickable="false" bounds="[957,985][1012,1053]""#,
            r#"id/aK" class="android.widget.ImageView" package="com.mt.mtxx.mtxx" content-desc="" enabled="true" clickable="false" bounds="[958,985][1012,1053]""#);
        assert!(!find_template_card(&xml, NAME).unwrap().applied);
    }

    #[test]
    fn navigation_refuses_desktop_coordinates_ambiguity_and_large_ancestors() {
        let control = |rect, clickable, children: &str| {
            node(
                "android.widget.FrameLayout",
                "",
                "",
                rect,
                clickable,
                children,
            )
        };
        let label = node(
            "android.widget.TextView",
            "",
            "Шаблоны",
            "[22,702][84,722]",
            r#"enabled="true" clickable="false""#,
            "",
        );
        let match_control = control(
            "[20,690][90,731]",
            r#"enabled="true" clickable="true""#,
            &label,
        );
        let frame = [0, 0, 374, 805];
        let xml = format!("<hierarchy>{match_control}</hierarchy>");
        assert_eq!(
            find_control(&xml, &["Шаблоны"], frame),
            Ok(Control {
                bounds: [20, 690, 90, 731],
                tap: [53, 712],
            })
        );
        let label_desc = xml.replace(r#"text="Шаблоны""#, r#"text="""#)
            .replace(r#"resource-id="" class="android.widget.TextView" package="com.mt.mtxx.mtxx" content-desc="""#,
                     r#"resource-id="" class="android.widget.TextView" package="com.mt.mtxx.mtxx" content-desc="Шаблоны""#);
        assert!(find_control(&label_desc, &["Шаблоны"], frame).is_ok());
        let doubled = format!("<hierarchy>{match_control}{match_control}</hierarchy>");
        assert!(matches!(
            find_control(&doubled, &["Шаблоны"], frame),
            Err(MatchError::UnsafeControl(reason)) if reason.reason == "ambiguous-control"
        ));
        let wide = control(
            "[0,680][374,800]",
            r#"enabled="true" clickable="true""#,
            &label,
        );
        assert!(matches!(
            find_control(&format!("<hierarchy>{wide}</hierarchy>"), &["Шаблоны"], frame),
            Err(MatchError::UnsafeControl(reason)) if reason.reason == "oversized-clickable-ancestor"
        ));
        assert_eq!(
            find_control(&xml, &["Редактор"], frame),
            Err(MatchError::Missing)
        );
    }

    #[test]
    fn clipped_control_is_tappable_only_where_the_exact_label_is_fully_visible() {
        let label_for = |rect| {
            node(
                "android.widget.TextView",
                "",
                "Ретушь",
                rect,
                r#"enabled="true" clickable="false""#,
                "",
            )
        };
        let layout = |label: &str| {
            let item = node(
                "android.widget.FrameLayout",
                "",
                "",
                "[334,690][400,746]",
                r#"enabled="true" clickable="true""#,
                label,
            );
            let viewport = node(
                "android.widget.HorizontalScrollView",
                "",
                "",
                "[0,688][374,750]",
                r#"enabled="true" clickable="false""#,
                &item,
            );
            format!("<hierarchy>{viewport}</hierarchy>")
        };
        let frame = [0, 0, 374, 805];
        let good = layout(&label_for("[340,725][368,740]"));
        let clipped = layout(&label_for("[348,725][378,740]"));
        let result = find_control(&good, &["Ретушь"], frame).unwrap();
        assert_eq!(result.bounds, [334, 690, 400, 746]);
        assert_eq!(result.tap, [354, 732]);
        assert!(matches!(find_control(&clipped, &["Ретушь"], frame),
            Err(MatchError::UnsafeControl(reason))
                if reason.name == "Ретушь" && reason.reason == "label-outside-viewport-or-control"
                    && reason.control == Some([334, 690, 400, 746])
                    && reason.viewport == Some([0, 688, 374, 750])
                    && reason.label == Some([348, 725, 378, 740])));
    }

    #[test]
    fn main_editor_template_label_does_not_identify_retouch_toolbar() {
        let control = |title: &str, x: i32| {
            node(
                "android.widget.TextView",
                "",
                title,
                &format!("[{x},700][{},726]", x + 50),
                r#"enabled="true" clickable="true""#,
                "",
            )
        };
        let frame = [0, 0, 374, 805];
        let main = format!(
            "<hierarchy>{}{}{}</hierarchy>",
            control("Шаблоны", 12),
            control("Эффекты", 66),
            control("Ретушь", 310)
        );
        assert_eq!(is_retouch_toolbar(&main, frame), Ok(false));
        assert_eq!(
            find_control(&main, &["Ретушь"], frame).unwrap().tap,
            [335, 713]
        );
        let inner = format!(
            "<hierarchy>{}{}{}{}</hierarchy>",
            control("Зубы", 12),
            control("Шаблоны", 68),
            control("Макияж", 176),
            control("Редактор", 310)
        );
        assert_eq!(is_retouch_toolbar(&inner, frame), Ok(true));
        let conflicting = inner.replace(
            "</hierarchy>",
            &format!("{}</hierarchy>", control("Ретушь", 255)),
        );
        assert_eq!(
            is_retouch_toolbar(&conflicting, frame),
            Err(MatchError::Ambiguous)
        );
    }
}
