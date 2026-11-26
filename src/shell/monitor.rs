// SPDX-License-Identifier: GPL-3.0-only

use derive_more::{Deref, DerefMut};
use indexmap::IndexMap;
use smithay::{
    desktop::{
        WindowSurfaceType, layer_map_for_output,
        utils::{bbox_from_surface_tree, output_update},
    },
    output::{Output, Scale},
    reexports::wayland_server::{Client, backend::GlobalId, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle, Size, Transform},
    wayland::{
        session_lock::LockSurface,
        shell::wlr_layer::{KeyboardInteractivity, Layer},
    },
};

use crate::{
    config::{self, Direction, ModeConfig},
    render::SurfaceUnder,
};

use super::{Tag, Views, WindowId, Windows};

pub trait OutputExt {
    fn geometry(&self) -> Rectangle<i32, Logical>;
    fn usable_area(&self) -> Rectangle<i32, Logical>;
    fn exclusive_layer(&self) -> Option<WlSurface>;
    fn enter_tree(&self, root: &WlSurface);
}

impl OutputExt for Output {
    fn geometry(&self) -> Rectangle<i32, Logical> {
        let mode = self.current_mode().expect("output has a mode");
        let scale = self.current_scale().fractional_scale();
        let size = mode.size.to_f64().to_logical(scale).to_i32_round();
        Rectangle::from_size(self.current_transform().transform_size(size))
    }

    fn usable_area(&self) -> Rectangle<i32, Logical> {
        layer_map_for_output(self).non_exclusive_zone()
    }

    fn exclusive_layer(&self) -> Option<WlSurface> {
        let map = layer_map_for_output(self);
        [Layer::Overlay, Layer::Top].iter().find_map(|&l| {
            map.layers_on(l)
                .rev()
                .find(|s| {
                    s.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive
                })
                .map(|s| s.wl_surface().clone())
        })
    }

    fn enter_tree(&self, root: &WlSurface) {
        let bbox = bbox_from_surface_tree(root, (0, 0));
        output_update(self, Some(bbox), root);
    }
}

#[derive(Debug)]
pub struct MonitorSettings {
    pub tags: Vec<String>,
    pub scale: Option<Scale>,
    pub pos: Option<Point<i32, Logical>>,
    pub mode: Option<ModeConfig>,
    pub transform: Option<Transform>,
    pub background: [f32; 4],
}

impl Default for MonitorSettings {
    fn default() -> Self {
        Self {
            tags: config::default_tags(),
            scale: None,
            pos: None,
            mode: None,
            transform: None,
            background: [0.0; 4],
        }
    }
}

impl MonitorSettings {
    pub fn resolve(
        rules: &[config::OutputRule],
        name: &str,
        make: &str,
        model: &str,
        serial: &str,
    ) -> Self {
        let mut s = Self::default();
        for rule in rules {
            if !rule.r#match.matches(name, make, model, serial) {
                continue;
            }
            if let Some(t) = &rule.tags {
                s.tags = t.clone();
            }
            s.scale = rule.scale.map(Scale::Fractional).or(s.scale);
            s.pos = rule.pos.map(Point::from).or(s.pos);
            s.mode = rule.mode.or(s.mode);
            s.transform = rule.transform.map(Transform::from).or(s.transform);
            s.background = rule.background.map_or(s.background, |c| c.0);
        }
        if s.tags.is_empty() {
            s.tags = config::default_tags();
        }
        s
    }
}

#[derive(Debug)]
pub struct Monitor {
    pub output: Output,
    pub geometry: Rectangle<f64, Logical>,
    pub global: GlobalId,
    pub settings: MonitorSettings,
    pub tags: Vec<Tag>,
    pub active_tag: usize,
    pub prev_tag: usize,
    pub lock_surface: Option<LockSurface>,
    pub views: Views,
}

impl Monitor {
    pub fn new(
        output: Output,
        global: GlobalId,
        settings: MonitorSettings,
        layout: &config::Layout,
    ) -> Self {
        let mut tags = Vec::new();
        tags.resize_with(settings.tags.len(), Tag::default);
        for tag in &mut tags {
            tag.layout.config = layout.clone();
        }
        let view = tags[0].recompute_layout(&mut Windows::default(), &output);
        let views = Views::new(view);
        Self {
            output,
            geometry: Rectangle::default(),
            global,
            settings,
            tags,
            active_tag: 0,
            prev_tag: 0,
            lock_surface: None,
            views,
        }
    }

    pub fn tag(&self) -> &Tag {
        &self.tags[self.active_tag]
    }

    pub fn tag_mut(&mut self) -> &mut Tag {
        &mut self.tags[self.active_tag]
    }

    pub fn map(&mut self, id: WindowId, tags: Option<Vec<usize>>) {
        if let Some(tags) = tags {
            for t in tags {
                if t < self.tags.len() {
                    self.tags[t].add(id);
                }
            }
        } else {
            self.tag_mut().add(id);
        }
    }

    pub fn unmap(&mut self, id: WindowId) {
        for tag in &mut self.tags {
            tag.remove(id);
        }
    }

    pub fn move_to_tag(&mut self, ws: &mut Windows, tag: usize) {
        if tag >= self.tags.len() {
            return;
        }
        let Some(id) = self.tag().focused_id() else {
            return;
        };
        if let Some(we) = ws.get_mut(id) {
            we.set_fullscreen(false);
        }
        for t in &mut self.tags {
            t.remove(id);
        }
        self.tags[tag].add(id);
    }

    pub fn toggle_tag(&mut self, tag: usize) {
        if tag >= self.tags.len() {
            return;
        }
        let Some(id) = self.tag().focused_id() else {
            return;
        };
        if self.tags[tag].contains(id) {
            let count = self.tags.iter().filter(|t| t.contains(id)).count();
            if count > 1 {
                self.tags[tag].remove(id);
            }
        } else {
            self.tags[tag].add(id);
        }
    }

    pub fn set_active_tag(&mut self, tag: usize) {
        if tag >= self.tags.len() || tag == self.active_tag {
            return;
        }
        self.prev_tag = self.active_tag;
        self.active_tag = tag;
    }

    pub fn toggle_prev_tag(&mut self) {
        std::mem::swap(&mut self.active_tag, &mut self.prev_tag);
    }

    pub fn next_tiled_size(&self) -> Size<i32, Logical> {
        self.tag().next_tiled_size(self.output.usable_area())
    }

    pub fn recompute_layout(&mut self, ws: &mut Windows) {
        let view = self.tags[self.active_tag].recompute_layout(ws, &self.output);
        self.views.push_back(view);
    }

    pub fn window_ids(&self) -> Vec<WindowId> {
        self.tags
            .iter()
            .flat_map(|t| &t.focus_stack)
            .copied()
            .collect()
    }

    pub fn update_rules(&mut self, config: &config::Config) {
        let props = self.output.physical_properties();
        let settings = MonitorSettings::resolve(
            &config.outputs,
            &self.output.name(),
            &props.make,
            &props.model,
            &props.serial_number,
        );
        // move windows from removed tags to the last remaining tag
        let new_len = settings.tags.len();
        if new_len < self.tags.len() {
            let mut orphaned = Vec::new();
            for tag in &self.tags[new_len..] {
                orphaned.extend_from_slice(&tag.focus_stack);
            }
            self.tags.truncate(new_len);
            let dest = new_len - 1;
            for id in orphaned {
                self.tags[dest].add(id);
            }
        }
        self.tags.resize_with(new_len, Tag::default);
        self.active_tag = self.active_tag.min(new_len - 1);
        self.prev_tag = self.prev_tag.min(new_len - 1);
        self.settings = settings;
        for tag in &mut self.tags {
            tag.layout.config = config.layout.clone();
        }
    }
}

#[derive(Debug, Default, Deref, DerefMut)]
pub struct Monitors {
    #[deref]
    #[deref_mut]
    map: IndexMap<Output, Monitor>,
    bounds: Rectangle<i32, Logical>,
}

impl Monitors {
    pub fn add(&mut self, mon: Monitor) {
        self.insert(mon.output.clone(), mon);
        self.arrange_outputs();
    }

    pub fn remove(&mut self, output: &Output) -> Option<Monitor> {
        let mon = self.shift_remove(output)?;
        self.arrange_outputs();
        Some(mon)
    }

    pub fn bounds(&self) -> Rectangle<i32, Logical> {
        self.bounds
    }

    pub fn arrange_outputs(&mut self) {
        let width = |mon: &Monitor| mon.output.geometry().size.w;
        let configured_right_edge = |mon: &Monitor| Some(mon.settings.pos?.x + width(mon));
        let right_edges = self.values().filter_map(configured_right_edge);
        let mut next_x = right_edges.max().unwrap_or(0);

        for mon in self.values_mut() {
            let size = mon.output.geometry().size;
            let pos = match mon.settings.pos {
                Some(pos) => pos,
                None => {
                    let pos = Point::new(next_x, 0);
                    next_x += size.w;
                    pos
                }
            };
            if mon.output.current_location() != pos {
                mon.output.change_current_state(None, None, None, Some(pos));
            }
            mon.geometry = Rectangle::new(pos, size).to_f64();
        }

        let rects = self.values().map(|mon| mon.geometry);
        let bounds = rects.reduce(Rectangle::merge).unwrap_or_default();
        self.bounds = bounds.to_i32_round();
    }

    pub fn fallback_output(&self) -> Option<&Output> {
        self.keys().next()
    }

    pub fn output_named(&self, name: &str) -> Option<&Output> {
        self.keys().find(|o| o.name() == name)
    }

    pub fn neighbour(&self, output: &Output, direction: Direction) -> Option<&Monitor> {
        use Direction::*;
        let from = self.get(output)?.geometry;
        let from_far = from.loc + from.size;
        let offset = |mon: &&Monitor| {
            let far = mon.geometry.loc + mon.geometry.size;
            match direction {
                Left => from_far.x - far.x,
                Right => mon.geometry.loc.x - from.loc.x,
                Up => from_far.y - far.y,
                Down => mon.geometry.loc.y - from.loc.y,
            }
        };
        let in_band = |mon: &&Monitor| {
            let loc = mon.geometry.loc;
            let far = loc + mon.geometry.size;
            match direction {
                Left | Right => loc.y < from_far.y && far.y > from.loc.y,
                Up | Down => loc.x < from_far.x && far.x > from.loc.x,
            }
        };
        let candidates = self
            .values()
            .filter(|mon| offset(mon) > 0.0 && in_band(mon));
        candidates.min_by(|a, b| offset(a).total_cmp(&offset(b)))
    }

    pub fn exclusive_layer(&self) -> Option<WlSurface> {
        self.keys().find_map(|output| output.exclusive_layer())
    }

    fn monitor_at(&self, pos: Point<f64, Logical>) -> Option<&Monitor> {
        self.values().find(|mon| mon.geometry.contains(pos))
    }

    pub fn output_at(&self, pos: Point<f64, Logical>) -> Option<&Output> {
        Some(&self.monitor_at(pos)?.output)
    }

    pub fn surface_under(
        &self,
        ws: &Windows,
        pos: Point<f64, Logical>,
        locked: bool,
    ) -> SurfaceUnder {
        let Some(mon) = self.monitor_at(pos) else {
            return SurfaceUnder::default();
        };
        let origin = mon.geometry.loc;
        let mut under = mon.surface_under(ws, pos - origin, locked);
        if let Some((_, surface_loc)) = &mut under.surface {
            *surface_loc += origin;
        }
        under
    }

    pub fn clamp(&self, from: Point<f64, Logical>, to: Point<f64, Logical>) -> Point<f64, Logical> {
        if self.monitor_at(to).is_some() {
            return to;
        }
        let Some(mon) = self.monitor_at(from).or(self.values().next()) else {
            return to;
        };
        clamp_inside(to, mon.geometry)
    }

    pub fn window_rect(&self, ws: &Windows, id: WindowId) -> Option<Rectangle<i32, Logical>> {
        let newest = self.values().filter_map(|mon| mon.views.back());
        let mut elements = newest.flat_map(|view| view.stack(ws));
        elements.find(|e| e.id == id).map(|e| e.rect)
    }

    pub fn surface_location<'a>(
        &'a self,
        ws: &'a Windows,
        surface: &WlSurface,
    ) -> Option<(&'a Output, Point<i32, Logical>)> {
        match ws.find_by_surface(surface) {
            Some(id) => {
                let we = &ws[id];
                // TODO: more straightforward location lookup
                let rect = self.window_rect(ws, id).unwrap_or_default();
                Some((&we.output, we.surface_loc(rect.loc)))
            }
            None => self.keys().find_map(|output| {
                let map = layer_map_for_output(output);
                let layer = map.layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)?;
                Some((output, map.layer_geometry(layer)?.loc))
            }),
        }
    }

    pub fn contains_window(&self, id: WindowId) -> bool {
        self.values()
            .any(|m| m.views.iter().any(|v| v.contains(id)))
    }

    pub fn shows_window(&self, id: WindowId) -> bool {
        self.values().any(|m| m.views.front().contains(id))
    }

    pub fn update_rules(&mut self, config: &config::Config) {
        for mon in self.values_mut() {
            mon.update_rules(config);
        }
    }

    pub fn ready_clients(&self) -> impl Iterator<Item = Client> + '_ {
        self.values().flat_map(|mon| mon.views.ready_clients())
    }

    pub fn clear_lock_surfaces(&mut self) {
        for mon in self.values_mut() {
            mon.lock_surface = None;
        }
    }

    pub fn on_lock_commit(&self, root: &WlSurface) -> Option<&Output> {
        let mon = self
            .values()
            .find(|mon| mon.lock_surface.as_ref().map(LockSurface::wl_surface) == Some(root))?;
        mon.output.enter_tree(root);
        Some(&mon.output)
    }
}

pub fn clamp_inside(
    pos: Point<f64, Logical>,
    rect: Rectangle<f64, Logical>,
) -> Point<f64, Logical> {
    let far = rect.loc + rect.size;
    // exclude edge at max x / y
    Point::new(
        pos.x.max(rect.loc.x).min(far.x.next_down()),
        pos.y.max(rect.loc.y).min(far.y.next_down()),
    )
}

#[cfg(test)]
mod tests {
    use smithay::output::{Mode, PhysicalProperties, Subpixel};

    use super::*;
    use crate::config::{Color, OutputMatch, OutputRule, OutputTransform};

    fn rule(name: Option<&str>) -> OutputRule {
        OutputRule {
            r#match: OutputMatch {
                name: name.map(|n| ron::from_str(&format!("\"{n}\"")).unwrap()),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn output(transform: Transform, scale: f64) -> Output {
        let output = Output::new(
            "test".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "test".into(),
                model: "test".into(),
                serial_number: "0".into(),
            },
        );
        let mode = Mode {
            size: (1000, 800).into(),
            refresh: 60_000,
        };
        let scale = Scale::Fractional(scale);
        output.change_current_state(Some(mode), Some(transform), Some(scale), None);
        output
    }

    #[test]
    fn geometry_is_the_logical_output_size() {
        let cases = [
            (Transform::Normal, 1.0, (1000, 800)),
            (Transform::_90, 1.0, (800, 1000)),
            (Transform::Flipped180, 1.0, (1000, 800)),
            (Transform::Normal, 2.0, (500, 400)),
            (Transform::_270, 2.0, (400, 500)),
            (Transform::Normal, 1.5, (667, 533)),
        ];
        for (transform, scale, size) in cases {
            let output = output(transform, scale);
            let expected = Rectangle::from_size(size.into());
            assert_eq!(output.geometry(), expected, "{transform:?} at {scale}");
            assert_eq!(output.usable_area(), expected, "{transform:?} at {scale}");
        }
    }

    #[test]
    fn empty_rules_gives_default_tags() {
        let s = MonitorSettings::resolve(&[], "DP-1", "Dell", "U2720Q", "ABC123");
        assert_eq!(s.tags, config::default_tags());
    }

    #[test]
    fn catch_all_rule_applies() {
        let mut r = rule(None);
        r.scale = Some(2.0);
        r.pos = Some((100, 200));
        r.transform = Some(OutputTransform::_90);
        r.background = Some(Color([1.0, 0.0, 0.0, 1.0]));

        let s = MonitorSettings::resolve(&[r], "DP-1", "Dell", "U2720Q", "ABC123");
        assert!(matches!(s.scale, Some(Scale::Fractional(v)) if v == 2.0));
        assert_eq!(s.pos, Some(Point::from((100, 200))));
        assert_eq!(s.transform, Some(Transform::_90));
        assert_eq!(s.background, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn name_filter_skips_non_matching() {
        let mut r = rule(Some("HDMI-A-1"));
        r.scale = Some(2.0);

        let s = MonitorSettings::resolve(&[r], "DP-1", "Dell", "U2720Q", "ABC123");
        assert!(s.scale.is_none());
    }

    #[test]
    fn later_rule_overrides_earlier() {
        let mut r1 = rule(None);
        r1.scale = Some(1.0);
        r1.tags = Some(vec!["a".into(), "b".into()]);

        let mut r2 = rule(Some("DP-1"));
        r2.scale = Some(2.0);
        r2.tags = Some(vec!["x".into()]);

        let s = MonitorSettings::resolve(&[r1, r2], "DP-1", "Dell", "U2720Q", "ABC123");
        assert!(matches!(s.scale, Some(Scale::Fractional(v)) if v == 2.0));
        assert_eq!(s.tags, vec!["x"]);
    }

    #[test]
    fn partial_override_preserves_earlier() {
        let mut r1 = rule(None);
        r1.scale = Some(1.5);
        r1.pos = Some((10, 20));

        let mut r2 = rule(None);
        r2.scale = Some(2.0);
        // no pos in r2

        let s = MonitorSettings::resolve(&[r1, r2], "DP-1", "Dell", "U2720Q", "ABC123");
        assert!(matches!(s.scale, Some(Scale::Fractional(v)) if v == 2.0));
        assert_eq!(s.pos, Some(Point::from((10, 20))));
    }

    #[test]
    fn mode_config_resolves() {
        let mut r = rule(None);
        r.mode = Some(ModeConfig {
            size: (2560, 1440),
            refresh: Some(144),
        });

        let s = MonitorSettings::resolve(&[r], "DP-1", "Dell", "U2720Q", "ABC123");
        let m = s.mode.unwrap();
        assert_eq!(m.size, (2560, 1440));
        assert_eq!(m.refresh, Some(144));
    }
}
