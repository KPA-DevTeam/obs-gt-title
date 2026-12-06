use std::path::{Path, PathBuf};

use image::AnimationDecoder;

use gt_core::model::{FillKind, GtDocument, Layer, LayerChild, ObjectKind};
use gt_core::package::{Package, PackageKind};
use gt_core::{ConvertOptions, parse, resolve};

use crate::error::Error;
use crate::model::{
    AnimKind, Animation, AutoSize, Axis, Blend, Crop, Direction, Easing, FontChoice, ImageFrame,
    Node, Paint, Rect, Scene, SizeMode, StoryKind, Storyboard, Ticker,
};

pub fn scene_from_package(package: &Package, mut document: GtDocument) -> Result<Scene, Error> {
    document.asset_names = package.asset_names();
    let mut warnings = resolve::collect_warnings(&document, &ConvertOptions::default());
    warnings.retain(|warning| {
        warning.code != "unsupported.storyboard.datachange"
            && warning.code != "unsupported.auto_size"
    });
    let canvas_size = (
        document.width.max(1.0) as f32,
        document.height.max(1.0) as f32,
    );
    let now = crate::format::local_now();
    let mut nodes = Vec::new();
    for (index, layer) in document.layers.iter().enumerate() {
        walk_layer(
            package,
            layer,
            0.0,
            0.0,
            canvas_size,
            &format!("l{index}"),
            &[],
            None,
            None,
            now,
            &mut nodes,
            &mut warnings,
        );
    }
    let storyboards = document
        .storyboards
        .iter()
        .enumerate()
        .map(|(index, storyboard)| {
            let kind = StoryKind::parse(storyboard.storyboard_type.as_deref());
            let label = storyboard
                .storyboard_type
                .clone()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "TransitionIn".to_string());
            let mut animations: Vec<Animation> = storyboard
                .animations
                .iter()
                .map(|animation| Animation {
                    kind: AnimKind::parse(&animation.kind),
                    target: animation.object.clone().unwrap_or_default(),
                    duration: parse_seconds(animation.duration.as_deref(), 1.0),
                    delay: parse_seconds(animation.delay.as_deref(), 0.0),
                    easing: Easing::parse(animation.interpolation.as_deref()),
                    direction: Direction::parse(animation.direction.as_deref()),
                    reverse: animation.reversed,
                    center_axis: if animation
                        .center_axis
                        .as_deref()
                        .is_some_and(|axis| axis.eq_ignore_ascii_case("Y"))
                    {
                        Axis::Y
                    } else {
                        Axis::X
                    },
                })
                .collect();
            for extra in &storyboard.unknown_children {
                if extra.tag.eq_ignore_ascii_case("Hidden")
                    && let Some(target) = extra.attributes.get("Object")
                {
                    animations.push(Animation {
                        kind: AnimKind::Hidden,
                        target: target.clone(),
                        duration: 0.0,
                        delay: 0.0,
                        easing: Easing::Linear,
                        direction: Direction::Left,
                        reverse: false,
                        center_axis: Axis::X,
                    });
                }
            }
            Storyboard {
                id: format!("{label}#{index}"),
                label,
                kind,
                animations,
            }
        })
        .collect::<Vec<_>>();
    for node in &mut nodes {
        let sequence = storyboards
            .iter()
            .flat_map(|storyboard| &storyboard.animations)
            .find(|animation| {
                animation.kind == AnimKind::ImageSequence
                    && node.names.iter().any(|name| name == &animation.target)
            });
        if let Some(animation) = sequence {
            node.sequence_duration = animation.duration.max(0.05);
        } else if let Paint::Image { frames, .. } = &node.paint
            && frames.len() > 1
        {
            node.sequence_duration = (frames.len() as f32 / 8.0).max(0.05);
        }
    }
    let mut scene = Scene {
        width: document.width.max(1.0) as f32,
        height: document.height.max(1.0) as f32,
        nodes,
        storyboards,
        warnings,
    };
    crate::layout::layout(&mut scene, None);
    Ok(scene)
}

pub async fn load_path(path: impl AsRef<Path>) -> Result<Scene, Error> {
    let path = path.as_ref();
    let mut package = Package::open(path).await?;
    let normalized = normalize_document_xml(&package.document_xml);
    let document = parse::parse_document(&normalized)?;
    package.load_external_images(&document).await?;
    scene_from_package(&package, document)
}

pub fn load_path_blocking(path: impl AsRef<Path>) -> Result<Scene, Error> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Error::Message(error.to_string()))?;
    runtime.block_on(load_path(path))
}

pub fn load_xml(xml: &str) -> Result<Scene, Error> {
    let package = Package::from_xml_bytes(
        PathBuf::from("title.gtxml"),
        xml.as_bytes(),
        PackageKind::Gtxml,
    )?;
    let normalized = normalize_document_xml(&package.document_xml);
    let document = parse::parse_document(&normalized)?;
    scene_from_package(&package, document)
}

pub fn load_zip_bytes(bytes: &[u8]) -> Result<Scene, Error> {
    let package = Package::from_zip_bytes(PathBuf::from("title.gtzip"), bytes)?;
    let normalized = normalize_document_xml(&package.document_xml);
    let document = parse::parse_document(&normalized)?;
    scene_from_package(&package, document)
}

#[allow(clippy::too_many_arguments)]
fn walk_layer(
    package: &Package,
    layer: &Layer,
    origin_x: f32,
    origin_y: f32,
    canvas_size: (f32, f32),
    path: &str,
    ancestors: &[String],
    inherited_clip: Option<Rect>,
    inherited_mask: Option<&str>,
    now: crate::format::DateTime,
    out: &mut Vec<Node>,
    warnings: &mut Vec<gt_core::Warning>,
) {
    let origin_x = origin_x + layer.location.x as f32;
    let origin_y = origin_y + layer.location.y as f32;
    let mut names = ancestors.to_vec();
    names.push(layer.name.clone());
    let layer_bounds = Rect {
        x: origin_x,
        y: origin_y,
        w: if layer.dimensions.x > 0.0 {
            layer.dimensions.x as f32
        } else {
            canvas_size.0
        },
        h: if layer.dimensions.y > 0.0 {
            layer.dimensions.y as f32
        } else {
            canvas_size.1
        },
    };
    let layer_clip = combine_clip(
        combine_clip(inherited_clip, Some(layer_bounds)),
        extract_clip_rect(
            &layer.extra_attrs,
            &layer.unknown_children,
            origin_x,
            origin_y,
            layer_bounds,
        ),
    );
    let layer_mask = extract_mask_name(&layer.unknown_children);
    let active_mask = layer_mask.as_deref().or(inherited_mask);
    for (index, child) in layer.objects.iter().enumerate() {
        match child {
            LayerChild::Layer(nested) => {
                walk_layer(
                    package,
                    nested,
                    origin_x,
                    origin_y,
                    canvas_size,
                    &format!("{path}_{index}"),
                    &names,
                    layer_clip,
                    active_mask,
                    now,
                    out,
                    warnings,
                );
            }
            LayerChild::Object(object) => {
                if !object.kind.renders_html() {
                    continue;
                }
                let key = format!("{path}_{index}_{}", slug(&object.name));
                let mut node_names = names.clone();
                node_names.push(object.name.clone());
                let rect = Rect {
                    x: origin_x + object.location.x as f32,
                    y: origin_y + object.location.y as f32,
                    w: (object.dimensions.x as f32).max(1.0),
                    h: (object.dimensions.y as f32).max(1.0),
                };
                let text = object.text.clone().unwrap_or_default();
                let rendered_text = crate::format::evaluate_text(&text, now, None);
                let mut style = object.style.clone();
                if object
                    .extra_attrs
                    .get("TextEffect")
                    .is_some_and(|value| value.eq_ignore_ascii_case("uppercase"))
                {
                    style.auto_upper_case = true;
                }
                let mut effects = object.effects.clone();
                if effects.mask.is_none()
                    && let Some(mask) = active_mask
                {
                    effects.mask = Some(mask.to_string());
                }
                let clip_rect = combine_clip(
                    layer_clip,
                    extract_clip_rect(
                        &object.extra_attrs,
                        &object.unknown_children,
                        rect.x,
                        rect.y,
                        rect,
                    ),
                );
                let paint = match object.kind {
                    ObjectKind::TextBlock | ObjectKind::Text3D | ObjectKind::Ticker => {
                        Paint::Text {
                            color: solid_color(&object.fill),
                            fill: Box::new(object.fill.clone()),
                        }
                    }
                    ObjectKind::Rectangle | ObjectKind::Ellipse | ObjectKind::Triangle => {
                        let picture = match &object.fill.kind {
                            FillKind::Picture { source, .. } => {
                                decode_frames(package, source, &object.name, warnings)
                                    .into_iter()
                                    .next()
                            }
                            _ => None,
                        };
                        let mut stroke = object.stroke.clone();
                        if stroke.thickness.is_none()
                            && let Some(raw) = object.extra_attrs.get("StrokeThickness")
                            && let Ok(val) = raw.trim().parse::<f64>()
                        {
                            stroke.thickness = Some(val);
                        }
                        Paint::Shape {
                            kind: object.kind,
                            fill: Box::new(object.fill.clone()),
                            stroke: Box::new(stroke),
                            radius: object.radius.unwrap_or(0.0) as f32,
                            picture,
                        }
                    }
                    ObjectKind::Image | ObjectKind::QrCode | ObjectKind::ImageSequence => {
                        let frames = object
                            .image_source
                            .as_deref()
                            .map(|source| decode_frames(package, source, &object.name, warnings))
                            .unwrap_or_default();
                        if object.kind == ObjectKind::QrCode && frames.is_empty() {
                            Paint::Empty
                        } else {
                            Paint::Image {
                                frames,
                                size_mode: SizeMode::parse(object.size_mode.as_deref()),
                            }
                        }
                    }
                    ObjectKind::Unknown => Paint::Empty,
                };
                let (bounding_of, padding) = object
                    .bounding
                    .as_ref()
                    .map(|bounding| {
                        (
                            Some(bounding.object.clone()),
                            parse_padding(&bounding.padding),
                        )
                    })
                    .unwrap_or((None, (0.0, 0.0, 0.0, 0.0)));
                let font = FontChoice::from_style(&style);
                out.push(Node {
                    key,
                    name: object.name.clone(),
                    kind: object.kind,
                    names: node_names,
                    authored: rect,
                    rect,
                    layer_rect: layer_bounds,
                    rotation: object.rotate.unwrap_or(0.0) as f32,
                    opacity: normalize_opacity(object.opacity),
                    visible: object.visible,
                    is_mask_source: false,
                    clip_rect,
                    paint,
                    effects,
                    style,
                    font,
                    effective_font_size: None,
                    text,
                    rendered_text,
                    countdown: None,
                    bounding_of,
                    padding,
                    auto_size: AutoSize::parse(object.style.auto_size.as_deref()),
                    ticker: if object.kind == ObjectKind::Ticker {
                        Some(Ticker {
                            speed: object.ticker_speed.unwrap_or(2.0).max(0.1) as f32,
                            direction: Direction::parse(object.ticker_direction.as_deref()),
                        })
                    } else {
                        None
                    },
                    sequence_duration: 1.0,
                });
            }
        }
    }
}

fn combine_clip(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.intersect(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

fn extract_mask_name(children: &[gt_core::model::UnknownNode]) -> Option<String> {
    for node in children {
        if node.tag.eq_ignore_ascii_case("Mask") || node.tag.ends_with(".Mask") {
            if let Some(name) = node.attributes.get("Object") {
                return Some(name.clone());
            }
            if let Some(found) = extract_mask_name(&node.children) {
                return Some(found);
            }
        }
    }
    None
}

fn extract_clip_rect(
    extra_attrs: &std::collections::BTreeMap<String, String>,
    children: &[gt_core::model::UnknownNode],
    origin_x: f32,
    origin_y: f32,
    self_bounds: Rect,
) -> Option<Rect> {
    let mut clip: Option<Rect> = None;
    let clip_to_bounds = extra_attrs
        .get("ClipToBounds")
        .or_else(|| extra_attrs.get("Clip"))
        .is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            )
        });
    if clip_to_bounds && self_bounds.w > 0.0 && self_bounds.h > 0.0 {
        clip = combine_clip(clip, Some(self_bounds));
    }
    for node in children {
        if node.tag.eq_ignore_ascii_case("Clip") || node.tag.ends_with(".Clip") {
            if let Some(rect) = parse_clip_node(node, origin_x, origin_y) {
                clip = combine_clip(clip, Some(rect));
            }
            for child in &node.children {
                if let Some(rect) = parse_clip_node(child, origin_x, origin_y) {
                    clip = combine_clip(clip, Some(rect));
                }
            }
        }
    }
    clip
}

fn parse_clip_node(
    node: &gt_core::model::UnknownNode,
    origin_x: f32,
    origin_y: f32,
) -> Option<Rect> {
    if let Some(raw) = node
        .attributes
        .get("Rect")
        .or_else(|| node.attributes.get("Bounds"))
    {
        let parts: Vec<f32> = raw
            .split(',')
            .filter_map(|p| p.trim().parse::<f32>().ok())
            .collect();
        if parts.len() >= 4 {
            return Some(Rect {
                x: origin_x + parts[0],
                y: origin_y + parts[1],
                w: parts[2].max(0.0),
                h: parts[3].max(0.0),
            });
        }
    }
    if let Some(dims) = node.attributes.get("Dimensions") {
        let d = gt_core::model::Vec3::parse(dims);
        let loc = node
            .attributes
            .get("Location")
            .map(|value| gt_core::model::Vec3::parse(value))
            .unwrap_or_else(gt_core::model::Vec3::zero);
        if d.x > 0.0 && d.y > 0.0 {
            return Some(Rect {
                x: origin_x + loc.x as f32,
                y: origin_y + loc.y as f32,
                w: d.x as f32,
                h: d.y as f32,
            });
        }
    }
    None
}

fn decode_frames(
    package: &Package,
    source: &str,
    object_name: &str,
    warnings: &mut Vec<gt_core::Warning>,
) -> Vec<ImageFrame> {
    let entries = package.sequence_entries(source);
    let sources = if entries.is_empty() {
        vec![source.to_string()]
    } else {
        entries
    };
    let mut frames = Vec::new();
    let mut found_any = false;
    for entry in &sources {
        if let Some(bytes) = lookup_bytes_flexible(package, entry) {
            found_any = true;
            frames.extend(decode_sequence(bytes));
        }
    }
    if !found_any {
        warnings.push(
            gt_core::Warning::new(
                "image.missing",
                format!("embedded image '{source}' was not found in the package"),
            )
            .with_object(object_name),
        );
    } else if frames.is_empty() {
        warnings.push(
            gt_core::Warning::new(
                "image.decode_failed",
                format!("embedded image '{source}' could not be decoded"),
            )
            .with_object(object_name),
        );
    }
    frames
}

fn lookup_bytes_flexible<'a>(package: &'a Package, source: &str) -> Option<&'a [u8]> {
    if let Some(bytes) = package.lookup_bytes(source) {
        return Some(bytes);
    }
    let normalized = source.replace('\\', "/").trim().to_ascii_lowercase();
    let entry_key = package
        .lookup_entry(source)
        .map(|entry| entry.replace('\\', "/").trim().to_ascii_lowercase());
    let targets = [entry_key.as_deref(), Some(normalized.as_str())];
    for target in targets.into_iter().flatten() {
        let target_base = target.rsplit('/').next().unwrap_or(target);
        if let Some((_, bytes)) = package.files.iter().find(|(name, _)| {
            let lower = name.replace('\\', "/").trim().to_ascii_lowercase();
            lower == target || lower.rsplit('/').next().unwrap_or(&lower) == target_base
        }) {
            return Some(bytes.as_slice());
        }
    }
    None
}

fn decode_image(bytes: &[u8]) -> Option<ImageFrame> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(ImageFrame {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

pub fn decode_sequence(bytes: &[u8]) -> Vec<ImageFrame> {
    let gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    if gif
        && let Ok(decoder) = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
        && let Ok(frames) = decoder.into_frames().collect::<Result<Vec<_>, _>>()
        && !frames.is_empty()
    {
        return frames
            .into_iter()
            .map(|frame| {
                let buffer = frame.into_buffer();
                ImageFrame {
                    width: buffer.width(),
                    height: buffer.height(),
                    rgba: buffer.into_raw(),
                }
            })
            .collect();
    }
    decode_image(bytes).into_iter().collect()
}

fn solid_color(fill: &gt_core::model::Fill) -> [u8; 4] {
    match &fill.kind {
        FillKind::Solid { color } => [color.r, color.g, color.b, color.a],
        _ => [255, 255, 255, 255],
    }
}

fn normalize_opacity(value: Option<f64>) -> f32 {
    match value {
        None => 1.0,
        Some(value) if value > 1.0 => (value as f32 / 100.0).clamp(0.0, 1.0),
        Some(value) => (value as f32).clamp(0.0, 1.0),
    }
}

pub fn parse_padding(raw: &str) -> (f32, f32, f32, f32) {
    let parts: Vec<f32> = raw
        .split(',')
        .map(|part| part.trim().parse().unwrap_or(0.0))
        .collect();
    match parts.as_slice() {
        [one] => (*one, *one, *one, *one),
        [horizontal, vertical] => (*horizontal, *vertical, *horizontal, *vertical),
        [left, top, right, bottom] => (*left, *top, *right, *bottom),
        _ => (0.0, 0.0, 0.0, 0.0),
    }
}

pub fn parse_seconds(raw: Option<&str>, default: f32) -> f32 {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return default;
    };
    if let Ok(value) = raw.parse::<f32>() {
        return value.max(0.0);
    }
    let parts: Vec<&str> = raw.split(':').collect();
    if parts.len() == 3
        && let (Ok(hours), Ok(minutes), Ok(seconds)) = (
            parts[0].parse::<f32>(),
            parts[1].parse::<f32>(),
            parts[2].parse::<f32>(),
        )
    {
        return (hours * 3600.0 + minutes * 60.0 + seconds).max(0.0);
    }
    default
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

pub fn blend_of(node: &Node) -> Blend {
    match node
        .effects
        .compositing
        .as_deref()
        .map(|value| value.to_ascii_lowercase())
        .as_deref()
    {
        Some("additive") => Blend::Additive,
        Some("replace") => Blend::Replace,
        _ => Blend::Normal,
    }
}

pub fn crop_of(node: &Node) -> Option<Crop> {
    let crop = node.effects.crop.as_ref()?;
    let range = crop.range.as_deref().unwrap_or("0,0,1,1");
    let (left, top, right, bottom) = parse_padding(range);
    let raw_feather = crop
        .feather
        .as_deref()
        .and_then(|value| value.split(',').next())
        .and_then(|value| value.trim().parse::<f32>().ok())
        .unwrap_or(0.0)
        .max(0.0);
    let feather = if raw_feather > 1.0 {
        (raw_feather / 100.0).min(0.5)
    } else {
        raw_feather
    };
    Some(Crop {
        left: left.clamp(0.0, 1.0),
        top: top.clamp(0.0, 1.0),
        right: right.clamp(0.0, 1.0),
        bottom: bottom.clamp(0.0, 1.0),
        feather,
    })
}

pub(crate) fn normalize_document_xml(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0;
    while let Some(rel) = xml[cursor..].find("<Brush") {
        let start = cursor + rel;
        out.push_str(&xml[cursor..start]);
        let after_name = start + "<Brush".len();
        let is_brush_tag = matches!(
            xml.as_bytes().get(after_name).copied(),
            Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')
        );
        if !is_brush_tag {
            out.push_str("<Brush");
            cursor = after_name;
            continue;
        }
        let Some(open_end) = find_tag_end(xml, after_name) else {
            out.push_str(&xml[start..]);
            return out;
        };
        let open_tag = &xml[start..=open_end];
        let self_closing = open_tag[..open_tag.len() - 1].trim_end().ends_with('/');
        if self_closing {
            out.push_str(open_tag);
            cursor = open_end + 1;
            continue;
        }
        let Some(close_rel) = xml[open_end + 1..].find("</Brush>") else {
            out.push_str(open_tag);
            cursor = open_end + 1;
            continue;
        };
        let body_start = open_end + 1;
        let body_end = body_start + close_rel;
        let close_end = body_end + "</Brush>".len();
        let attr_str = &xml[after_name..open_end];
        let body = &xml[body_start..body_end];
        if let Some(rewritten) = rewrite_brush(attr_str, body) {
            out.push_str(&rewritten);
        } else {
            out.push_str(&xml[start..close_end]);
        }
        cursor = close_end;
    }
    out.push_str(&xml[cursor..]);
    out
}

fn rewrite_brush(attr_str: &str, body: &str) -> Option<String> {
    let brush_type = xml_attr(attr_str, "Type")?;
    if brush_type.eq_ignore_ascii_case("Bitmap") {
        let bitmap_attrs = find_child_tag_attrs(body, "Bitmap")?;
        let source =
            xml_attr(bitmap_attrs, "Source").or_else(|| xml_attr(bitmap_attrs, "ImageSource"))?;
        let raw_mode = xml_attr(attr_str, "SizeMode")
            .or_else(|| xml_attr(bitmap_attrs, "SizeMode"))
            .unwrap_or("Stretch");
        let size_mode = if raw_mode.eq_ignore_ascii_case("Original") {
            "Stretch"
        } else {
            raw_mode
        };
        return Some(format!(
            "<Picture Source=\"{source}\" SizeMode=\"{size_mode}\" />"
        ));
    }
    if brush_type.eq_ignore_ascii_case("LinearGradient") {
        let angle = xml_attr(attr_str, "Angle")
            .and_then(|value| value.trim().parse::<f64>().ok())
            .or_else(|| {
                let start = xml_attr(attr_str, "StartPoint")?;
                let end = xml_attr(attr_str, "EndPoint")?;
                gradient_angle(start, end)
            })
            .unwrap_or(0.0);
        let wrap = xml_attr(attr_str, "Wrap")
            .map(|value| format!(" Wrap=\"{value}\""))
            .unwrap_or_default();
        return Some(format!(
            "<LinearGradientBrush Angle=\"{angle}\"{wrap}>{body}</LinearGradientBrush>"
        ));
    }
    if brush_type.eq_ignore_ascii_case("RadialGradient") {
        let wrap = xml_attr(attr_str, "Wrap")
            .map(|value| format!(" Wrap=\"{value}\""))
            .unwrap_or_default();
        return Some(format!(
            "<RadialGradientBrush{wrap}>{body}</RadialGradientBrush>"
        ));
    }
    None
}

fn gradient_angle(start: &str, end: &str) -> Option<f64> {
    let (x1, y1) = parse_point(start)?;
    let (x2, y2) = parse_point(end)?;
    Some((y2 - y1).atan2(x2 - x1).to_degrees())
}

fn parse_point(raw: &str) -> Option<(f64, f64)> {
    let mut parts = raw.split(',');
    let x = parts.next()?.trim().parse::<f64>().ok()?;
    let y = parts.next()?.trim().parse::<f64>().ok()?;
    Some((x, y))
}

fn find_tag_end(xml: &str, from: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut i = from;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_child_tag_attrs<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let needle = format!("<{tag}");
    let mut cursor = 0;
    while let Some(rel) = xml[cursor..].find(&needle) {
        let start = cursor + rel + needle.len();
        if matches!(
            xml.as_bytes().get(start).copied(),
            Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')
        ) {
            let end = find_tag_end(xml, start)?;
            return Some(&xml[start..end]);
        }
        cursor = start;
    }
    None
}

fn xml_attr<'a>(attrs: &'a str, target: &str) -> Option<&'a str> {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            continue;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let value = &attrs[val_start..i];
        if i < bytes.len() {
            i += 1;
        }
        if name.eq_ignore_ascii_case(target) {
            return Some(value);
        }
    }
    None
}
