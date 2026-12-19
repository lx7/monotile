// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::render_elements_from_surface_tree,
            },
            glow::GlowRenderer,
        },
    },
    input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Scale, Transform},
    wayland::compositor,
};

use tracing::warn;
use xcursor::{CursorTheme, parser::parse_xcursor};

use super::MonotileElement;

static FALLBACK_CURSOR_DATA: &[u8] = include_bytes!("../../resources/cursor.rgba");

struct Cursor {
    buffer: MemoryRenderBuffer,
    hotspot: Point<i32, Logical>,
}

struct DndIcon {
    surface: WlSurface,
    offset: Point<i32, Logical>,
}

impl DndIcon {
    fn on_commit(&mut self, surface: &WlSurface) -> bool {
        if &self.surface == surface {
            let delta = compositor::with_states(surface, |states| {
                states
                    .cached_state
                    .get::<compositor::SurfaceAttributes>()
                    .current()
                    .buffer_delta
                    .take()
            });
            self.offset += delta.unwrap_or_default();
            true
        } else {
            false
        }
    }
}

pub struct CursorManager {
    pub status: CursorImageStatus,
    pub override_icon: Option<CursorIcon>,
    dnd_icon: Option<DndIcon>,
    pub scale: f32,
    pub hotspot: Point<i32, Logical>,
    pub size: u32,
    theme: CursorTheme,
    cache: HashMap<String, Cursor>,
}

impl CursorManager {
    pub fn new(scale: f32, theme: &str, size: u32) -> Self {
        let mut cursor_manager = Self {
            status: CursorImageStatus::default_named(),
            override_icon: None,
            dnd_icon: None,
            scale,
            hotspot: Point::default(),
            theme: CursorTheme::load(theme),
            size,
            cache: HashMap::new(),
        };
        cursor_manager.load_default_icon(theme);
        cursor_manager
    }

    pub fn set_theme(&mut self, theme: &str, size: u32) {
        self.theme = CursorTheme::load(theme);
        self.size = size;
        self.cache.clear();
        self.load_default_icon(theme);
    }

    fn load_default_icon(&mut self, theme: &str) {
        if !self.load_icon(CursorIcon::Default) {
            warn!("failed to load xcursor theme {theme}, using fallback");
            let buffer = MemoryRenderBuffer::from_slice(
                FALLBACK_CURSOR_DATA,
                Fourcc::Argb8888,
                (64, 64),
                1,
                Transform::Normal,
                None,
            );
            self.cache.insert(
                "default".to_string(),
                Cursor {
                    buffer,
                    hotspot: (1, 1).into(),
                },
            );
        }
    }

    fn load_icon(&mut self, icon: CursorIcon) -> bool {
        let name = icon.name();
        if self.cache.contains_key(name) {
            return true;
        }
        if let Some(cached) = load_xcursor(&self.theme, name, self.size) {
            self.cache.insert(name.to_string(), cached);
            return true;
        }
        false
    }

    fn get_icon(&mut self, icon: CursorIcon) -> &Cursor {
        if !self.load_icon(icon) {
            return &self.cache["default"];
        }
        &self.cache[icon.name()]
    }

    pub fn set_dnd_icon(&mut self, surface: Option<WlSurface>) {
        self.dnd_icon = surface.map(|surface| DndIcon {
            surface,
            offset: Point::default(),
        });
    }

    pub fn clear_dnd_icon(&mut self) {
        self.dnd_icon = None;
    }

    pub fn dnd_icon_surface(&self) -> Option<&WlSurface> {
        self.dnd_icon.as_ref().map(|icon| &icon.surface)
    }

    fn cursor_surface(&self) -> Option<&WlSurface> {
        match &self.status {
            CursorImageStatus::Surface(s) => Some(s),
            _ => None,
        }
    }

    pub fn on_commit(&mut self, surface: &WlSurface) -> bool {
        if self.cursor_surface() == Some(surface) {
            true
        } else if let Some(icon) = &mut self.dnd_icon {
            icon.on_commit(surface)
        } else {
            false
        }
    }

    pub fn elements(
        &mut self,
        renderer: &mut GlowRenderer,
        pos: Point<f64, Logical>,
    ) -> Vec<MonotileElement> {
        if let CursorImageStatus::Surface(s) = &self.status
            && !s.is_alive()
        {
            self.status = CursorImageStatus::default_named();
        }
        if let Some(icon) = &self.dnd_icon
            && !icon.surface.is_alive()
        {
            self.dnd_icon = None;
        }
        let scale = Scale::from(self.scale as f64);

        let (hotspot, mut elems) = if let Some(icon) = self.override_icon {
            let cached = self.get_icon(icon);
            let hotspot = cached.hotspot;
            let loc = (pos - hotspot.to_f64()).to_physical_precise_round(scale);
            let elems = match MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                loc,
                &cached.buffer,
                None,
                None,
                None,
                Kind::Cursor,
            ) {
                Ok(elem) => vec![MonotileElement::Memory(elem)],
                Err(_) => vec![],
            };
            (hotspot, elems)
        } else {
            self.status_elements(renderer, pos, scale)
        };
        self.hotspot = hotspot;

        if let Some(icon) = &self.dnd_icon {
            let loc = (pos + icon.offset.to_f64()).to_physical_precise_round(scale);
            let icon_elems: Vec<MonotileElement> = render_elements_from_surface_tree(
                renderer,
                &icon.surface,
                loc,
                scale,
                1.0,
                Kind::Unspecified,
            );
            elems.extend(icon_elems);
        }
        elems
    }

    fn status_elements(
        &mut self,
        renderer: &mut GlowRenderer,
        pos: Point<f64, Logical>,
        scale: Scale<f64>,
    ) -> (Point<i32, Logical>, Vec<MonotileElement>) {
        match &self.status {
            CursorImageStatus::Hidden => (Point::default(), vec![]),
            CursorImageStatus::Named(icon) => {
                let cached = self.get_icon(*icon);
                let hotspot = cached.hotspot;
                let loc = (pos - hotspot.to_f64()).to_physical_precise_round(scale);
                let elems = match MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    loc,
                    &cached.buffer,
                    None,
                    None,
                    None,
                    Kind::Cursor,
                ) {
                    Ok(elem) => vec![MonotileElement::Memory(elem)],
                    Err(_) => vec![],
                };
                (hotspot, elems)
            }
            CursorImageStatus::Surface(surface) => {
                let hotspot = compositor::with_states(surface, |states| {
                    states
                        .data_map
                        .get::<CursorImageSurfaceData>()
                        .map(|d| d.lock().unwrap().hotspot)
                        .unwrap_or_default()
                });
                let loc = (pos - hotspot.to_f64()).to_physical_precise_round(scale);
                let elems = render_elements_from_surface_tree(
                    renderer,
                    surface,
                    loc,
                    scale,
                    1.0,
                    Kind::Cursor,
                );
                (hotspot, elems)
            }
        }
    }
}

fn load_xcursor(theme: &CursorTheme, name: &str, size: u32) -> Option<Cursor> {
    let path = theme.load_icon(name)?;
    let data = std::fs::read(path).ok()?;

    let images = parse_xcursor(&data)?;
    let nearest = images
        .iter()
        .min_by_key(|img| (size as i32 - img.size as i32).abs())?;
    let (w, h) = (nearest.width, nearest.height);
    let img = images
        .into_iter()
        .find(|img| img.width == w && img.height == h)?;

    let buffer = MemoryRenderBuffer::from_slice(
        &img.pixels_rgba,
        Fourcc::Argb8888,
        (w as i32, h as i32),
        1,
        Transform::Normal,
        None,
    );
    Some(Cursor {
        buffer,
        hotspot: (img.xhot as i32, img.yhot as i32).into(),
    })
}
