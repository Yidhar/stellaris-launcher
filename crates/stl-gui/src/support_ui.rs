//! "Support the author" (Settings): the author's WeChat reward code and page on Afdian, in a sheet the user opens. Nothing is loaded from
//! the network, and nothing asks for it. Also our own two cards at the start of the news strip (Play): the site, and this sheet.

use super::*;
use crate::site_i18n::t;

const PAGE: &str = "https://ifdian.net/a/yidhar";
const WECHAT: &[u8] = include_bytes!("../assets/support/wechat.png");
const AFDIAN: &[u8] = include_bytes!("../assets/support/afdian.jpg");
/// The code in each picture with its white margin: left, top and side. The whole pictures are mostly frame, and shrunk to fit the window
/// their codes are too small for a phone to read.
const WECHAT_CODE: [u32; 3] = [288, 148, 460];
const AFDIAN_CODE: [u32; 3] = [277, 546, 196];
/// how large the codes are shown
const SIDE: f32 = 300.0;

/// Our own cards in the news strip. They are there without a connection and with the news turned off.
#[derive(Clone, Copy, PartialEq)]
pub enum Own {
    Site,
    Support,
}

impl Own {
    pub const ALL: [Own; 2] = [Own::Site, Own::Support];

    pub fn width(self) -> f32 {
        match self {
            Own::Site => 236.0,
            Own::Support => 176.0,
        }
    }

    /// The artwork, without words (those are drawn in the user's language).
    fn art(self) -> &'static [u8] {
        match self {
            Own::Site => include_bytes!("../assets/support/card-site.png"),
            Own::Support => include_bytes!("../assets/support/card-support.png"),
        }
    }
}

/// The pictures, decoded when the sheet is first opened.
pub struct Codes {
    wechat: egui::TextureHandle,
    afdian: egui::TextureHandle,
}

impl Codes {
    fn load(ctx: &egui::Context) -> Option<Codes> {
        let one = |name: &str, bytes: &[u8], [x, y, side]: [u32; 3]| {
            let picture = image::load_from_memory(bytes).ok()?;
            // to the pixels it is shown at: the graphics card's own shrinking would drop some of the code's dots
            let px = (SIDE * ctx.pixels_per_point()).round() as u32;
            let rgba = picture.crop_imm(x, y, side, side).resize_exact(px, px, image::imageops::FilterType::Lanczos3).to_rgba8();
            let image = egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &rgba);
            Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
        };
        Some(Codes { wechat: one("support-wechat", WECHAT, WECHAT_CODE)?, afdian: one("support-afdian", AFDIAN, AFDIAN_CODE)? })
    }
}

impl App {
    pub fn own_card(&mut self, ui: &mut Ui, own: Own, rect: Rect, acts: &Acts) {
        let lang = self.lang;
        let tex = self.own_art[own as usize]
            .get_or_insert_with(|| {
                let p = image::load_from_memory(own.art()).map(|p| p.to_rgba8()).unwrap_or_default();
                let image = egui::ColorImage::from_rgba_unmultiplied([p.width() as usize, p.height() as usize], &p);
                ui.ctx().load_texture(format!("own-card-{}", own as usize), image, egui::TextureOptions::LINEAR)
            })
            .clone();
        let resp = ui.interact(rect, egui::Id::new(("own-card", own as usize)), Sense::click());
        // a little dimmed like the news cards beside it, and at full brightness under the pointer
        let lit = ui.ctx().animate_bool_with_time(resp.id.with("lit"), resp.hovered(), 0.18);
        theme::cover_image(ui, rect, tex.id(), tex.size_vec2(), theme::RADIUS, Color32::from_gray((225.0 + 30.0 * lit) as u8));
        let (title, text, room) = match own {
            Own::Site => (t(lang, "own.site"), t(lang, "own.site_text"), 116.0),
            Own::Support => (t(lang, "support.title"), t(lang, "own.support_text"), rect.width() - 28.0),
        };
        let small = ui.painter().layout(text.to_string(), egui::FontId::proportional(11.5), theme::white(200), room);
        let big = ui.painter().layout(title.to_string(), egui::FontId::new(17.0, bold()), Color32::WHITE, room);
        let y = rect.bottom() - 14.0 - small.size().y;
        ui.painter().galley(pos2(rect.left() + 14.0, y - 4.0 - big.size().y), big, Color32::WHITE);
        ui.painter().galley(pos2(rect.left() + 14.0, y), small, Color32::WHITE);
        if own == Own::Site {
            let host = stl_core::site::SITE.trim_start_matches("https://");
            ui.painter().text(rect.min + vec2(14.0, 12.0), egui::Align2::LEFT_TOP, host, egui::FontId::proportional(10.0), theme::white(170));
        }
        // a thin rim, brighter under the pointer
        let rim = egui::Stroke::new(1.0, theme::white((40.0 + 60.0 * lit) as u8));
        ui.painter().add(Shape::rect_stroke(rect, egui::CornerRadius::same(theme::RADIUS as u8), rim, egui::StrokeKind::Inside));
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        match own {
            Own::Site => {
                if resp.on_hover_text(stl_core::site::SITE).clicked() {
                    acts.push(Act::Open(stl_core::site::SITE.to_string()));
                }
            }
            Own::Support => {
                if resp.clicked() {
                    self.support = Support::Open(None);
                }
            }
        }
    }

    /// The row in Settings.
    pub fn support_section(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        theme::section(ui, t(lang, "support.title"));
        glass(ui, 16.0, 0.0, |ui| {
            let mut rows = Rows::new();
            rows.row(ui, 56.0, 130.0, false, |ui| {
                ui.label(t(lang, "support.row"));
            }, |ui| {
                if pill_button(ui, t(lang, "support.open"), ButtonStyle::Tinted(BLUE), true).clicked() {
                    self.support = Support::Open(None);
                }
            });
        });
    }

    pub fn support_sheet(&mut self, ctx: &egui::Context) {
        let lang = self.lang;
        let Support::Open(codes) = &mut self.support else { return };
        if codes.is_none() {
            *codes = Codes::load(ctx);
        }
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::new("support")).frame(Self::sheet_frame()).show(ctx, |ui| {
            ui.label(RichText::new(t(lang, "support.title")).size(22.0).family(bold()));
            ui.label(RichText::new(t(lang, "support.note")).size(12.5).color(SECONDARY));
            ui.add_space(14.0);
            if let Some(c) = codes {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 20.0;
                    for (tex, name) in [(&c.wechat, "support.wechat"), (&c.afdian, "support.afdian")] {
                        ui.vertical(|ui| {
                            ui.add(egui::Image::new((tex.id(), vec2(SIDE, SIDE))).corner_radius(12.0));
                            ui.add_space(8.0);
                            ui.label(RichText::new(t(lang, name)).size(13.0).color(SECONDARY));
                        });
                    }
                });
            }
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill_button(ui, t(lang, "support.page"), ButtonStyle::Filled(BLUE), true).on_hover_text(PAGE).clicked() {
                    open_link(PAGE);
                }
                close = pill_button(ui, t(lang, "link.close"), ButtonStyle::Plain(SECONDARY), true).clicked();
            });
        });
        if close || resp.should_close() {
            self.support = Support::Closed;
        }
    }
}

#[derive(Default)]
pub enum Support {
    #[default]
    Closed,
    Open(Option<Codes>),
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pictures_decode() {
        assert!(super::Own::ALL.iter().all(|o| image::load_from_memory(o.art()).is_ok()));
        for (bytes, [x, y, side]) in [(super::WECHAT, super::WECHAT_CODE), (super::AFDIAN, super::AFDIAN_CODE)] {
            let p = image::load_from_memory(bytes).unwrap();
            assert!(x + side <= p.width() && y + side <= p.height());
        }
    }
}
