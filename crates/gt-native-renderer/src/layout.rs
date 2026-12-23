use crate::font::{FontCatalog, measure_text};
use crate::model::{AutoSize, Node, Rect, Scene};

pub fn layout(scene: &mut Scene, fonts: Option<&mut FontCatalog>) {
    for node in &mut scene.nodes {
        node.effective_font_size = None;
        if node.bounding_of.is_none() {
            node.rect = node.authored;
        }
    }
    if let Some(fonts) = fonts {
        for node in &mut scene.nodes {
            if !matches!(node.paint, crate::model::Paint::Text { .. }) {
                continue;
            }
            if node.auto_size == AutoSize::Fixed {
                continue;
            }
            let max_width = if !wraps(node) {
                100_000.0
            } else {
                node.authored.w
            };
            let measured = measure_text(
                fonts,
                &node.rendered_text,
                &node.font,
                &node.style,
                max_width,
            );
            match node.auto_size {
                AutoSize::Grow => {
                    node.rect.w = measured.width.ceil().max(node.authored.w).max(1.0);
                    node.rect.h = measured.height.ceil().max(node.authored.h).max(1.0);
                }
                AutoSize::Shrink => {
                    let target_w = (node.authored.w * 0.985).max(1.0);
                    if measured.width > target_w || measured.height > node.authored.h {
                        let mut lo = 1.0_f32;
                        let mut hi = node.font.size.max(1.0);
                        let mut probe = node.font.clone();
                        for _ in 0..12 {
                            let mid = (lo + hi) * 0.5;
                            probe.size = mid;
                            let m = measure_text(
                                fonts,
                                &node.rendered_text,
                                &probe,
                                &node.style,
                                max_width,
                            );
                            if m.width <= target_w && m.height <= node.authored.h {
                                lo = mid;
                            } else {
                                hi = mid;
                            }
                        }
                        node.effective_font_size = Some(lo.floor().max(1.0));
                    }
                }
                AutoSize::Fixed => {}
            }
        }
    }
    for _ in 0..8 {
        let snapshot: Vec<(String, Rect)> = scene
            .nodes
            .iter()
            .map(|node| (node.name.clone(), node.rect))
            .collect();
        for node in &mut scene.nodes {
            let Some(target) = node.bounding_of.clone() else {
                continue;
            };
            let Some((_, rect)) = snapshot.iter().find(|(name, _)| name == &target) else {
                continue;
            };
            let (left, top, right, bottom) = node.padding;
            node.rect = Rect {
                x: rect.x - left,
                y: rect.y - top,
                w: (rect.w + left + right).max(1.0),
                h: (rect.h + top + bottom).max(1.0),
            };
        }
    }
}

fn wraps(node: &Node) -> bool {
    node.style
        .word_wrapping
        .as_deref()
        .is_some_and(|value| value.to_ascii_lowercase().contains("wrap"))
}
