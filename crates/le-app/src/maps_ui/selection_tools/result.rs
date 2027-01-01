use super::*;
use le_core::{Image, maps::AxisDir};

/// Operands are two distinct stored maps. A calculated table can never
/// become an input to another calculation or an editor write target.
pub(super) struct View {
    base: MapIndex,
    trim: MapIndex,
    multiply: bool,
    cursor: (usize, usize),
}

fn aligned(a: &MapDef, b: &MapDef, image: &Image, multiply: bool) -> Result<String, String> {
    a.validate(image.len())?;
    b.validate(image.len())?;
    if a.element_id != b.element_id || (a.rows, a.columns) != (b.rows, b.columns) {
        return Err("Choose maps with the same dimensions in one memory.".into());
    }
    if a.address == b.address && a.bits == b.bits {
        return Err("Choose two separate stored maps.".into());
    }
    for dir in [AxisDir::X, AxisDir::Y] {
        let x = a.axis_values(dir, image);
        let y = b.axis_values(dir, image);
        if a.axis(dir).unit.trim() != b.axis(dir).unit.trim() || x != y || x.iter().any(|x| !x.is_finite()) {
            return Err(format!("{} breakpoints or units differ.", dir.label()));
        }
    }
    let (left, right) = (a.unit.trim(), b.unit.trim());
    if !multiply && left != right {
        return Err("Addition requires the same output units.".into());
    }
    Ok(if !multiply || matches!(right, "" | "1" | "fraction" | "%") {
        left.to_owned()
    } else if left.is_empty() {
        right.to_owned()
    } else {
        format!("{left} × {right}")
    })
}

fn values(a: &MapDef, b: &MapDef, image: &Image, multiply: bool, (r, c): (usize, usize)) -> Option<[f64; 3]> {
    let (x, y) = (a.value_at(image, r, c)?, b.value_at(image, r, c)?);
    let z = if multiply { x * if b.unit.trim() == "%" { y / 100. } else { y } } else { x + y };
    [x, y, z].into_iter().all(f64::is_finite).then_some([x, y, z])
}

impl View {
    pub fn new(keys: Vec<MapIndex>) -> Self {
        Self { base: keys[0], trim: keys[1], multiply: false, cursor: (0, 0) }
    }

    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, packs: Packs<'_>, grid: &HexGrid) {
        dialog::window(ctx, "Base and trim · read-only").open(open).default_width(680.).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.multiply, false, "Add");
                ui.selectable_value(&mut self.multiply, true, "Multiply");
                if ui.button("Swap inputs").clicked() {
                    std::mem::swap(&mut self.base, &mut self.trim);
                }
            });
            let a = map(packs, self.base);
            let b = map(packs, self.trim);
            let op = if self.multiply { "×" } else { "+" };
            ui.strong(format!("{} ({:X}h) {op} {} ({:X}h)", a.name, a.address, b.name, b.address));
            if self.multiply && b.unit.trim() == "%" {
                ui.weak("The percentage is divided by 100 before multiplication.");
            }
            let image = &grid.image;
            let unit = match aligned(&a, &b, image, self.multiply) {
                Ok(u) => u,
                Err(e) => {
                    ui.label(e);
                    return;
                }
            };
            let x = a.axis_values(AxisDir::X, image);
            let y = a.axis_values(AxisDir::Y, image);
            let (rows, cols) = (a.rows as usize, a.columns as usize);
            if let Some([left, right, z]) = values(&a, &b, image, self.multiply, self.cursor) {
                ui.monospace(format!(
                    "R{} C{}   {left} {} {op} {right} {} = {z} {unit}",
                    self.cursor.0 + 1,
                    self.cursor.1 + 1,
                    a.unit,
                    b.unit
                ));
            } else {
                ui.weak("No finite result at this cell.");
            }
            let height = ui.text_style_height(&egui::TextStyle::Monospace) + 7.;
            egui::ScrollArea::both().max_height(380.).show_viewport(ui, |ui, visible| {
                let width = 102.;
                ui.set_min_size(egui::vec2(width * (1 + cols) as f32, height * (1 + rows) as f32));
                let origin = ui.min_rect().min;
                for i in (visible.top() / height) as usize..=(visible.bottom() / height).ceil().min(rows as f32) as usize {
                    for j in (visible.left() / width) as usize..=(visible.right() / width).ceil().min(cols as f32) as usize {
                        let rect = Rect::from_min_size(
                            origin + egui::vec2(width * j as f32, height * i as f32),
                            egui::vec2(width - 2., height - 1.),
                        );
                        let text = match (i, j) {
                            (0, 0) => unit.clone(),
                            (0, _) => format!("{}", x[j - 1]),
                            (_, 0) => format!("{}", y[i - 1]),
                            _ => {
                                values(&a, &b, image, self.multiply, (i - 1, j - 1)).map_or_else(|| "—".into(), |v| format!("{:.4}", v[2]))
                            }
                        };
                        if i == 0 || j == 0 {
                            ui.put(rect, egui::Label::new(egui::RichText::new(text).strong()).truncate());
                        } else {
                            let cell = (i - 1, j - 1);
                            let response = ui.put(rect, egui::Button::selectable(self.cursor == cell, text).truncate());
                            if response.hovered() || response.clicked() {
                                self.cursor = cell;
                            }
                        }
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_result_uses_physical_values_and_rejects_mismatched_axes_and_self_reference() {
        let mut a = MapDef::new("base", "e", 0, 2, 1, le_core::DataMode::U8);
        a.unit = "kPa".into();
        a.factor = 2.;
        let mut b = MapDef::new("trim", "e", 2, 2, 1, le_core::DataMode::U8);
        b.unit = "kPa".into();
        let image = Image::new(vec![40, 50, 10, 120]);
        assert_eq!(aligned(&a, &b, &image, false).unwrap(), "kPa");
        assert_eq!(values(&a, &b, &image, false, (0, 0)), Some([80., 10., 90.]));
        assert!(aligned(&a, &a, &image, false).is_err());
        b.unit = "%".into();
        assert!(aligned(&a, &b, &image, false).is_err());
        assert_eq!(values(&a, &b, &image, true, (0, 1)), Some([100., 120., 120.]));
        b.x_axis.unit = "rpm".into();
        assert!(aligned(&a, &b, &image, true).is_err());
        assert_eq!(image.revision(), 0);
    }
}
