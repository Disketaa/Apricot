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
    RetouchToolbarUnconfirmed,
    TemplatesControlMissing,
    TemplatePanelEmpty,
    CarouselCanScroll,
    Ambiguous,
    UnsafeCard,
    UnsafeControl(Box<RejectedControl>),
}

impl MatchError {
    pub fn waits_for_activation(&self) -> bool {
        matches!(self, Self::UnsafeControl(detail) if detail.reason == "disabled-node")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct TemplateCard {
    pub bounds: [i32; 4],
    pub applied: bool,
    pub processing: bool,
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
    enabled: Option<bool>,
    clickable: Option<bool>,
    visible: Option<bool>,
    scrollable: Option<bool>,
}

impl Node {
    fn enabled(&self) -> bool {
        self.enabled == Some(true)
    }

    fn clickable(&self) -> bool {
        self.clickable == Some(true)
    }

    fn hidden(&self) -> bool {
        self.visible == Some(false)
    }
}

fn flag(value: &str) -> Result<Option<bool>, MatchError> {
    match value {
        "true" => Ok(Some(true)),
        "false" => Ok(Some(false)),
        _ => Err(MatchError::InvalidHierarchy),
    }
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
            "enabled" => node.enabled = flag(&value)?,
            "clickable" => node.clickable = flag(&value)?,
            "visible-to-user" => node.visible = flag(&value)?,
            "scrollable" => node.scrollable = flag(&value)?,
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

#[derive(PartialEq, Eq)]
pub(super) enum NavigationWindow {
    Covered,
    Toolbar,
    CarouselCandidate,
    EmptyTemplatePanel,
}

// A repeat is safe only while the toolbar belongs to the single Meitu window
// and the target feed has not begun appearing, even if its layout is invalid.
pub(super) fn navigation_window(
    xml: &str,
    frame: [i32; 4],
) -> Result<NavigationWindow, MatchError> {
    let nodes = parse(xml)?;
    let mut roots = nodes.iter().filter(|node| node.parent.is_none());
    let own_window = roots
        .next()
        .is_some_and(|node| node.package == MEITU && node.enabled() && !node.hidden());
    if !own_window || roots.next().is_some() {
        return Ok(NavigationWindow::Covered);
    }
    // The empty template feed has no RecyclerView. Its real Meitu placeholder
    // still proves the panel is open and must suppress another toggle.
    if nodes.iter().enumerate().any(|(index, node)| {
        node.package == MEITU
            && node.id == "com.mt.mtxx.mtxx:id/tv_empty"
            && node.class == "android.widget.TextView"
            && node.enabled()
            && !node.hidden()
            && !node.text.trim().is_empty()
            && node.bounds.is_some_and(|rect| {
                lower_band(frame, rect)
                    && visible_viewport(&nodes, index, frame).is_some_and(|v| contains(v, rect))
            })
            && node.parent.is_some_and(|parent| {
                let parent = &nodes[parent];
                parent.package == MEITU
                    && parent.id == "com.mt.mtxx.mtxx:id/AQQ"
                    && parent.enabled()
                    && !parent.hidden()
                    && parent
                        .bounds
                        .zip(node.bounds)
                        .is_some_and(|(outer, inner)| contains(outer, inner))
            })
    }) {
        return Ok(NavigationWindow::EmptyTemplatePanel);
    }
    if nodes
        .iter()
        .any(|node| node.package == MEITU && node.id == CAROUSEL)
    {
        Ok(NavigationWindow::CarouselCandidate)
    } else {
        Ok(NavigationWindow::Toolbar)
    }
}

/// Profile/display freshness and full-carousel uniqueness belong to the caller.
/// This matcher only checks the supported layout of a single hierarchy sample.
pub fn find_template_card(xml: &str, exact_title: &str) -> Result<TemplateCard, MatchError> {
    find_template_card_in(xml, exact_title, false)
}

pub fn find_template_card_for_apply(
    xml: &str,
    exact_title: &str,
) -> Result<TemplateCard, MatchError> {
    find_template_card_in(xml, exact_title, true)
}

fn find_template_card_in(
    xml: &str,
    exact_title: &str,
    require_full_viewport: bool,
) -> Result<TemplateCard, MatchError> {
    if exact_title.trim().is_empty() {
        return Err(MatchError::InvalidName);
    }
    let nodes = parse(xml)?;
    let mut carousels = nodes.iter().enumerate().filter(|(_, n)| {
        n.package == MEITU && n.id == CAROUSEL && n.class.ends_with(".RecyclerView")
    });
    let (carousel, viewport) = carousels.next().ok_or(MatchError::UnsupportedLayout)?;
    if carousels.next().is_some() || !viewport.enabled() || viewport.hidden() {
        return Err(MatchError::UnsupportedLayout);
    }
    if require_full_viewport && viewport.scrollable != Some(false) {
        return Err(MatchError::CarouselCanScroll);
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
        .find(|&p| nodes[p].clickable())
        .ok_or(MatchError::UnsafeCard)?;
    let candidate = &nodes[card];
    let card_bounds = candidate.bounds.ok_or(MatchError::UnsafeCard)?;
    if candidate.package != MEITU
        || !contains(viewport, card_bounds)
        || !name.bounds.is_some_and(|b| contains(card_bounds, b))
        || std::iter::once(label)
            .chain(ancestors(&nodes, label).take_while(|&p| p != carousel))
            .any(|p| nodes[p].package != MEITU || !nodes[p].enabled() || nodes[p].hidden())
    {
        return Err(MatchError::UnsafeCard);
    }

    let mut markers = nodes.iter().enumerate().filter(|(index, marker)| {
        marker.package == MEITU
            && marker.id == APPLIED_OVERLAY
            && marker.class == "android.widget.ImageView"
            && ancestors(&nodes, *index).find(|&p| nodes[p].clickable()) == Some(card)
    });
    let applied = markers.next().is_some_and(|(index, marker)| {
        marker.bounds == Some(card_bounds)
            && !marker.hidden()
            && !ancestors(&nodes, index)
                .take_while(|&p| p != card)
                .any(|p| nodes[p].hidden())
    }) && markers.next().is_none();
    let processing = nodes.iter().enumerate().any(|(index, node)| {
        node.package == MEITU
            && node.id == "com.mt.mtxx.mtxx:id/progress_bar"
            && node.class == "android.widget.ProgressBar"
            && !node.hidden()
            && node.bounds.is_some_and(|b| contains(card_bounds, b))
            && ancestors(&nodes, index).find(|&p| nodes[p].clickable()) == Some(card)
            && !ancestors(&nodes, index)
                .take_while(|&p| p != card)
                .any(|p| nodes[p].hidden())
    });
    Ok(TemplateCard {
        bounds: card_bounds,
        applied,
        processing,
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
    pub path_flags: Vec<ControlNodeFlags>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ControlNodeFlags {
    pub role: &'static str,
    pub package: &'static str,
    pub enabled: Option<bool>,
    pub clickable: Option<bool>,
    pub visible: Option<bool>,
    pub bounds: Option<[i32; 4]>,
    pub blocked: bool,
}

fn control_flags(node: &Node, role: &'static str, blocked: bool) -> ControlNodeFlags {
    ControlNodeFlags {
        role,
        package: match node.package.as_str() {
            MEITU => "meitu",
            "" => "not-reported",
            _ => "other",
        },
        enabled: node.enabled,
        clickable: node.clickable,
        visible: node.visible,
        bounds: node.bounds,
        blocked,
    }
}

fn control_failure(node: &Node, metadata: bool) -> Option<&'static str> {
    if node.package != MEITU {
        return Some(if node.package.is_empty() {
            "package-not-reported"
        } else {
            "foreign-node"
        });
    }
    if node.hidden() {
        return Some("hidden-node");
    }
    match node.enabled {
        Some(true) => None,
        // An explicitly non-clickable caption/wrapper is not the control
        // receiving the tap. Its package, visibility and geometry still matter.
        Some(false) if metadata && node.clickable == Some(false) => None,
        Some(false) => Some("disabled-node"),
        None => Some("enabled-not-reported"),
    }
}

fn visible_viewport(nodes: &[Node], index: usize, frame: [i32; 4]) -> Option<[i32; 4]> {
    let mut visible = frame;
    for ancestor in ancestors(nodes, index)
        .map(|p| &nodes[p])
        .filter(|node| node.class.ends_with("ScrollView") || node.class.ends_with(".RecyclerView"))
    {
        if ancestor.package != MEITU || !ancestor.enabled() || ancestor.hidden() {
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
    // The title can be a decorative child whose enabled flag does not
    // represent the clickable control. Use the same guards as navigation.
    let has = |labels: &[&str]| find_control_in(&nodes, labels, frame).is_ok();
    let retouch =
        has(&["Редактор", "Editor"]) && (has(&["Зубы", "Teeth"]) || has(&["Макияж", "Makeup"]));
    // A visible main-editor marker still blocks navigation even if its own
    // click target is disabled or not safe enough to resolve.
    let main_editor_marker = |(index, node): (usize, &Node)| {
        node.package == MEITU
            && !node.hidden()
            && control_name(node, &["Ретушь", "Retouch"]).is_some()
            && node.bounds.is_some_and(|rect| {
                lower_band(frame, rect)
                    && visible_viewport(&nodes, index, frame).is_some_and(|v| contains(v, rect))
            })
    };
    if retouch && nodes.iter().enumerate().any(main_editor_marker) {
        return Err(MatchError::Ambiguous);
    }
    Ok(retouch)
}

/// Resolve the exact visible label to its nearest enabled clickable ancestor.
/// Only the label's verified interior may be tapped; the ancestor's raw center
/// can land offscreen on a horizontally clipped toolbar entry.
pub fn find_control(xml: &str, labels: &[&str], frame: [i32; 4]) -> Result<Control, MatchError> {
    find_control_in(&parse(xml)?, labels, frame)
}

fn find_control_in(
    nodes: &[Node],
    labels: &[&str],
    frame: [i32; 4],
) -> Result<Control, MatchError> {
    let [fl, ft, fr, fb] = frame;
    let mut matched = None;
    for (index, label) in nodes.iter().enumerate().filter(|(_, n)| n.package == MEITU) {
        let Some(name) = control_name(label, labels) else {
            continue;
        };
        let viewport = visible_viewport(nodes, index, frame);
        let reject_with_flags = |reason, control, path_flags| {
            MatchError::UnsafeControl(Box::new(RejectedControl {
                name: name.into(),
                reason,
                label: label.bounds,
                control,
                viewport,
                frame,
                path_flags,
            }))
        };
        let reject = |reason, control| reject_with_flags(reason, control, Vec::new());
        let card = std::iter::once(index)
            .chain(ancestors(nodes, index))
            .find(|&p| nodes[p].clickable())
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
        let mut disabled = None;
        for p in std::iter::once(index)
            .chain(ancestors(nodes, index))
            .take_while(|&p| p != card)
            .chain(std::iter::once(card))
        {
            let metadata = p != card && nodes[p].bounds.is_some_and(|b| contains(b, label_bounds));
            if let Some(reason) = control_failure(&nodes[p], metadata) {
                let evidence = || {
                    let mut flags = vec![control_flags(label, "label", p == index)];
                    if p != index && p != card {
                        flags.push(control_flags(&nodes[p], "ancestor", true));
                    }
                    flags.push(control_flags(control, "target", p == card));
                    flags
                };
                if reason != "disabled-node" {
                    return Err(reject_with_flags(reason, Some(bounds), evidence()));
                }
                if disabled.is_none() {
                    disabled = Some(reject_with_flags(reason, Some(bounds), evidence()));
                }
            }
        }
        if let Some(error) = disabled {
            return Err(error);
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
    fn application_requires_non_scrollable_carousel_and_exactly_one_card() {
        let xml = sample(&card(NAME, 957, false));
        assert_eq!(
            find_template_card_for_apply(&xml, NAME),
            Err(MatchError::CarouselCanScroll)
        );
        let flags = r#"enabled="true" clickable="false""#;
        let xml_with = |contents: &str, scrollable: &str| {
            sample(contents).replace(flags, &format!(r#"{flags} scrollable="{scrollable}""#))
        };
        assert_eq!(
            find_template_card_for_apply(&xml_with(&card(NAME, 957, false), "true"), NAME),
            Err(MatchError::CarouselCanScroll)
        );
        assert_eq!(
            find_template_card_for_apply(&xml_with(&card(NAME, 957, false), "false"), NAME)
                .unwrap()
                .bounds,
            BASE
        );
        let duplicate = format!("{}{}", card(NAME, 957, false), card(NAME, 1015, false));
        assert_eq!(
            find_template_card_for_apply(&xml_with(&duplicate, "false"), NAME),
            Err(MatchError::Ambiguous)
        );
    }

    #[test]
    fn exact_title_and_card_local_confirmation_survive_reordering() {
        let before = format!("{}{}", card(NAME, 957, false), card("тест", 1015, true));
        assert_eq!(
            find_template_card(&sample(&before), NAME),
            Ok(TemplateCard {
                bounds: BASE,
                applied: false,
                processing: false,
            })
        );
        let after = format!("{}{}", card("тест", 957, false), card(NAME, 1015, true));
        assert_eq!(
            find_template_card(&sample(&after), NAME),
            Ok(TemplateCard {
                bounds: [1015, 985, 1070, 1053],
                applied: true,
                processing: false,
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
                applied: true,
                processing: false,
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

    #[test]
    fn retouch_toolbar_accepts_decorative_labels_only_on_verified_controls() {
        let control = |title: &str, x: i32, y: i32, flags: &str| {
            let caption = node(
                "android.widget.TextView",
                "",
                title,
                &format!("[{},{}][{},{}]", x + 5, y + 26, x + 52, y + 44),
                r#"enabled="false" clickable="false""#,
                "",
            );
            node(
                "android.widget.FrameLayout",
                "",
                "",
                &format!("[{x},{y}][{},{}]", x + 58, y + 68),
                flags,
                &caption,
            )
        };
        let frame = [0, 0, 374, 805];
        let active = r#"enabled="true" clickable="true""#;
        let editor = control("Editor", 12, 704, active);
        let teeth = control("Teeth", 74, 704, active);
        let probe = |marker: &str| {
            is_retouch_toolbar(&format!("<hierarchy>{editor}{marker}</hierarchy>"), frame)
        };
        assert_eq!(probe(&teeth), Ok(true));
        assert_eq!(
            probe(&control(
                "Teeth",
                74,
                704,
                r#"enabled="false" clickable="true""#
            )),
            Ok(false)
        );
        assert_eq!(
            probe(&control(
                "Teeth",
                74,
                704,
                r#"enabled="true" clickable="true" visible-to-user="false""#
            )),
            Ok(false)
        );
        assert_eq!(probe(&teeth.replace(MEITU, "android")), Ok(false));
        assert_eq!(probe(&control("Teeth", 74, 200, active)), Ok(false));
        let contradictory = format!("{teeth}{}", control("Retouch", 310, 704, active));
        assert_eq!(probe(&contradictory), Err(MatchError::Ambiguous));
        let contradictory_disabled = format!(
            "{teeth}{}",
            control("Retouch", 310, 704, r#"enabled="false" clickable="true""#)
        );
        assert_eq!(probe(&contradictory_disabled), Err(MatchError::Ambiguous));
    }

    #[test]
    fn archived_apricot_helper_keeps_unreported_visibility_distinct() {
        // Sanitized main attributes and exact nesting from the older
        // meitu-export-1797773175425495900/ui.xml, not from the failed run.
        let xml = r#"<hierarchy>
<node text="" resource-id="com.mt.mtxx.mtxx:id/U0" class="android.widget.LinearLayout" package="com.mt.mtxx.mtxx" content-desc="" enabled="true" clickable="true" bounds="[18,360][356,408]">
<node text="Сохранить как шаблон" resource-id="" class="android.widget.TextView" package="com.mt.mtxx.mtxx" content-desc="" enabled="true" clickable="false" bounds="[70,373][356,394]">
</node>
</node>
</hierarchy>"#;
        let nodes = parse(xml).unwrap();
        assert_eq!(nodes[0].visible, None);
        assert!(nodes[0].enabled() && nodes[0].clickable() && !nodes[0].hidden());
        assert_eq!(nodes[1].parent, Some(0));
        assert_eq!(nodes[1].enabled, Some(true));
        assert_eq!(nodes[1].clickable, Some(false));
        assert_eq!(
            parse(&xml.replacen(r#"enabled="true""#, "", 1)).unwrap()[0].enabled,
            None
        );
    }

    #[test]
    fn known_retouch_geometry_waits_for_enablement_without_relaxing_guards() {
        // Geometry observed in run-mxwki2z3; the flag alternatives are
        // synthetic because that run did not retain its hierarchy.
        let xml = r#"<hierarchy>
<node text="" resource-id="" class="android.widget.FrameLayout" package="com.mt.mtxx.mtxx" content-desc="" enabled="true" clickable="true" bounds="[316,705][374,805]">
<node text="Ретушь" resource-id="" class="android.widget.TextView" package="com.mt.mtxx.mtxx" content-desc="" enabled="true" clickable="false" bounds="[326,755][364,771]">
</node>
</node>
</hierarchy>"#;
        let frame = [0, 0, 374, 805];
        let inspect = |sample: &str| find_control(sample, &["Ретушь"], frame);
        let marker = r#"enabled="true" clickable="false""#;
        let inert = r#"enabled="false" clickable="false""#;
        let disabled_label = xml.replace(marker, inert);
        assert_eq!(inspect(&disabled_label).unwrap().tap, [345, 763]);
        let caption = disabled_label
            .lines()
            .find(|line| line.contains("TextView"))
            .unwrap();
        let wrapper = r#"<node text="" class="android.widget.FrameLayout" package="com.mt.mtxx.mtxx" enabled="false" clickable="false" bounds="[316,705][374,805]">"#;
        let wrapped = disabled_label.replace(caption, &format!("{wrapper}{caption}</node>"));
        assert_eq!(inspect(&wrapped).unwrap().tap, [345, 763]);
        let hidden = disabled_label.replace(inert, &format!(r#"{inert} visible-to-user="false""#));
        assert!(inspect(&hidden).is_err());
        let foreign = wrapped.replace(wrapper, &wrapper.replace("com.mt.mtxx.mtxx", "android"));
        assert!(inspect(&foreign).is_err());
        let disabled = xml.replacen(r#"enabled="true""#, r#"enabled="false""#, 1);
        let unavailable = inspect(&disabled).unwrap_err();
        assert!(unavailable.waits_for_activation());
        assert!(matches!(unavailable, MatchError::UnsafeControl(detail)
            if detail.reason == "disabled-node" && detail.path_flags.iter().any(|flags|
                flags.role == "target" && flags.enabled == Some(false) && flags.blocked)));
        let omitted = xml.replacen(r#"enabled="true""#, "", 1);
        let error = inspect(&omitted).unwrap_err();
        assert!(!error.waits_for_activation());
        assert!(matches!(error, MatchError::UnsafeControl(detail)
            if detail.reason == "enabled-not-reported" && detail.path_flags.iter().any(|flags|
                flags.role == "target" && flags.enabled.is_none() && flags.blocked)));
        let foreign = xml.replacen("com.mt.mtxx.mtxx", "android", 1);
        let error = inspect(&foreign).unwrap_err();
        assert!(!error.waits_for_activation());
        assert!(matches!(error, MatchError::UnsafeControl(detail)
            if detail.reason == "foreign-node"));
        let hidden = xml.replacen(
            r#"enabled="true""#,
            r#"enabled="true" visible-to-user="false""#,
            1,
        );
        let error = inspect(&hidden).unwrap_err();
        assert!(!error.waits_for_activation());
        assert!(matches!(error, MatchError::UnsafeControl(detail)
            if detail.reason == "hidden-node"));
        assert_eq!(inspect(xml).unwrap().tap, [345, 763]);
    }
}
