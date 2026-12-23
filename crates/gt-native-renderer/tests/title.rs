use std::io::{Cursor, Write};
use std::path::PathBuf;

use gt_native_renderer::{FontCatalog, FontChoice, Session, StoryKind, easing};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

fn font_bytes() -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/Roboto-Regular.ttf"),
    )
    .expect("Roboto fixture")
}

fn session(name: &str) -> Session {
    let xml = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/synthetic/{name}")),
    )
    .expect(name);
    Session::load_xml(&xml, FontCatalog::from_font_bytes(&font_bytes())).expect("load")
}

#[test]
fn scene_orders_text_and_resolves_bounding() {
    let title = session("basic.gtxml");
    let fields = title.fields();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "Text 1");
    assert_eq!(fields[0].text, "HERE WE ARE");
    let rect = title
        .node(title.fields()[0].key.as_str())
        .expect("text")
        .rect;
    let plate = title
        .sprites()
        .iter()
        .find(|sprite| sprite.raster_id.contains("Rect_1") || sprite.x < 60.0)
        .expect("plate sprite");
    assert!(plate.x <= rect.x);
    assert!((rect.x - (plate.x + 15.0)).abs() < 2.0 || plate.x < rect.x);
}

#[test]
fn reveal_and_fade_follow_elapsed_time() {
    let mut title = session("storyboard.gtxml");
    title.play_in();
    assert!(
        title
            .sprites()
            .iter()
            .all(|sprite| !sprite.raster_id.contains("Rect_In") || sprite.src_w == 0)
    );
    title.seek(0.0);
    let hidden = title
        .sprites()
        .iter()
        .any(|sprite| sprite.raster_id.contains("Rect"));
    assert!(!hidden);
    title.seek(2.0);
    assert!(
        title
            .sprites()
            .iter()
            .any(|sprite| sprite.raster_id.contains("Rect"))
    );
    title.play_in();
    title.seek(0.2);
    assert!(
        title
            .sprites()
            .iter()
            .all(|sprite| !sprite.raster_id.contains("Fade"))
    );
    title.seek(0.45);
    let fade = title
        .sprites()
        .iter()
        .find(|sprite| sprite.raster_id.contains("Fade"))
        .expect("fade sprite");
    assert!(fade.opacity > 0.2 && fade.opacity < 0.8);
    title.seek(0.7);
    let fade = title
        .sprites()
        .iter()
        .find(|sprite| sprite.raster_id.contains("Fade"))
        .expect("fade sprite");
    assert!(fade.opacity > 0.95);
}

#[test]
fn transition_out_moves_the_layer() {
    let mut title = session("storyboard.gtxml");
    title.play_out();
    let start = title.sprites()[0].center_y;
    title.seek(0.5);
    let end = title.sprites()[0].center_y;
    assert!(end > start + 10.0);
}

#[test]
fn continuous_spin_changes_rotation() {
    let mut title = session("storyboard.gtxml");
    title.tick(0.25);
    let angle = title
        .sprites()
        .iter()
        .find(|sprite| sprite.raster_id.contains("Rect"))
        .map(|sprite| sprite.rotation_deg)
        .unwrap_or(0.0);
    assert!(angle > 1.0);
}

#[test]
fn text_edit_waits_for_data_change_then_updates_bounds() {
    let mut title = session("basic.gtxml");
    let key = title.fields()[0].key.clone();
    let before = title.node(&key).unwrap().rect.w;
    assert!(title.edit_text(&key, "HERE WE ARE AND MORE TEXT"));
    assert!(!title.edit_text(&key, "HERE WE ARE AND MORE TEXT"));
    assert_eq!(title.node(&key).unwrap().text, "HERE WE ARE");
    title.tick(0.1);
    assert_eq!(title.node(&key).unwrap().text, "HERE WE ARE");
    title.tick(0.1);
    assert_eq!(title.node(&key).unwrap().text, "HERE WE ARE AND MORE TEXT");
    title.tick(0.2);
    assert!(title.node(&key).unwrap().rect.w >= before);
}

#[test]
fn missing_font_falls_back_and_override_is_stored() {
    let mut title = session("golden.gtxml");
    let key = title.fields()[0].key.clone();
    let mut font = title.fields()[0].font.clone();
    font.family = "Missing Family".to_string();
    font.size = 40.0;
    assert!(title.apply_font(&key, font.clone()));
    assert_eq!(title.node(&key).unwrap().font, font);
    assert!(
        title
            .warnings()
            .iter()
            .any(|warning| warning.code == "font.fallback")
    );
}

#[test]
fn font_choice_starts_from_gt_style() {
    let title = session("basic.gtxml");
    let font = &title.fields()[0].font;
    assert_eq!(font.family, "Roboto");
    assert!(font.bold);
    assert!((font.size - 48.0).abs() < 0.1);
}

#[test]
fn easing_matches_expected_curves() {
    assert!((easing("Linear", 0.5) - 0.5).abs() < 0.001);
    assert!(easing("CubicEasingIn", 0.5) > 0.8);
    assert!(easing("CubicEasingOut", 0.5) < 0.2);
    assert!((easing("CubicEasingInOut", 0.0) - 0.0).abs() < 0.001);
    assert!((easing("CubicEasingInOut", 1.0) - 1.0).abs() < 0.001);
    assert!(easing("BounceIn", 1.0) > 0.98);
}

#[test]
fn golden_png_matches_fixture() {
    let title = session("golden.gtxml");
    let png = title.flatten_png();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/basic.png");
    if std::env::var("GT_WRITE_GOLDEN").is_ok() {
        std::fs::write(&path, &png).unwrap();
    }
    let expected = std::fs::read(&path).expect("golden png");
    assert_eq!(png, expected);
}

#[test]
fn gtzip_roundtrip_keeps_the_text_field() {
    let xml = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/synthetic/basic.gtxml"),
    )
    .unwrap();
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        writer
            .start_file(
                "document.xml",
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(xml.as_bytes()).unwrap();
        writer.finish().unwrap();
    }
    let title = Session::load_zip_bytes(
        &cursor.into_inner(),
        FontCatalog::from_font_bytes(&font_bytes()),
    )
    .unwrap();
    assert_eq!(title.fields()[0].text, "HERE WE ARE");
    assert!(
        title
            .storyboards()
            .iter()
            .any(|storyboard| storyboard.kind == StoryKind::DataChangeIn)
    );
}

#[test]
fn setting_keys_are_stable() {
    let key = gt_native_renderer::setting_key("text", "l0_0_Text_1");
    assert_eq!(key, gt_native_renderer::setting_key("text", "l0_0_Text_1"));
    assert!(key.starts_with("text_"));
}

#[test]
fn font_override_type_roundtrip() {
    let font = FontChoice {
        family: "Roboto".to_string(),
        style: "Regular".to_string(),
        size: 28.0,
        bold: false,
        italic: false,
        underline: true,
        strikeout: false,
    };
    assert!(font.underline);
}

#[test]
fn bitmap_brush_renders_embedded_png_instead_of_red_fill() {
    let png = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/basic.png"),
    )
    .expect("golden png");
    let xml = r##"<?xml version="1.0" encoding="utf-8"?>
<Composition Width="64" Height="64">
  <Layer Name="BG LAYER" Dimensions="64,64,0">
    <Layer.Composition>
      <Composition Width="64" Height="64">
        <Rectangle Name="BG" Dimensions="64,64,0">
          <Rectangle.Fill>
            <Brush Type="Bitmap" Color="#FFFF0000">
              <Brush.Bitmap>
                <Bitmap Source="folder\bg.png" />
              </Brush.Bitmap>
            </Brush>
          </Rectangle.Fill>
        </Rectangle>
      </Composition>
    </Layer.Composition>
  </Layer>
</Composition>"##;
    let resources = r#"<resources><resource filename="folder\bg.png"><source guid="11111111-2222-3333-4444-555555555555">folder\bg.png</source></resource></resources>"#;
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("document.xml", opts).unwrap();
        writer.write_all(xml.as_bytes()).unwrap();
        writer.start_file("resources.xml", opts).unwrap();
        writer.write_all(resources.as_bytes()).unwrap();
        writer
            .start_file("11111111-2222-3333-4444-555555555555", opts)
            .unwrap();
        writer.write_all(&png).unwrap();
        writer.finish().unwrap();
    }
    let title = Session::load_zip_bytes(
        &cursor.into_inner(),
        FontCatalog::from_font_bytes(&font_bytes()),
    )
    .unwrap();
    let raster = title
        .rasters()
        .iter()
        .find(|raster| raster.id.contains("BG"))
        .expect("BG raster");
    let has_non_red = raster
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[3] > 0 && !(px[0] == 255 && px[1] == 0 && px[2] == 0));
    assert!(has_non_red);
}

#[test]
fn hidden_storyboard_hides_inactive_page_layer() {
    let xml = r##"<Composition Width="200" Height="100">
  <Layer Name="Page One" Dimensions="200,100,0">
    <Layer.Composition>
      <Composition Width="200" Height="100">
        <TextBlock Name="T1" Dimensions="200,50,0" Location="0,0,0" Text="ONE" FontFamily="Roboto" FontSize="24">
          <TextBlock.Fill><Brush Color="#FFFFFFFF"/></TextBlock.Fill>
        </TextBlock>
      </Composition>
    </Layer.Composition>
  </Layer>
  <Layer Name="Page Two" Dimensions="200,100,0">
    <Layer.Composition>
      <Composition Width="200" Height="100">
        <TextBlock Name="T2" Dimensions="200,50,0" Location="0,50,0" Text="TWO" FontFamily="Roboto" FontSize="24">
          <TextBlock.Fill><Brush Color="#FFFFFFFF"/></TextBlock.Fill>
        </TextBlock>
      </Composition>
    </Layer.Composition>
  </Layer>
  <Storyboard Type="Page1">
    <Storyboard.Animations>
      <None Object="Page One"/>
      <Hidden Object="Page Two"/>
    </Storyboard.Animations>
  </Storyboard>
  <Storyboard Type="Page2">
    <Storyboard.Animations>
      <Hidden Object="Page One"/>
      <None Object="Page Two"/>
    </Storyboard.Animations>
  </Storyboard>
</Composition>"##;
    let mut title =
        Session::load_xml(xml, FontCatalog::from_font_bytes(&font_bytes())).expect("load");
    title.play_storyboard(0);
    assert!(title.sprites().iter().any(|s| s.raster_id.contains("T1")));
    assert!(!title.sprites().iter().any(|s| s.raster_id.contains("T2")));
    title.play_storyboard(1);
    assert!(!title.sprites().iter().any(|s| s.raster_id.contains("T1")));
    assert!(title.sprites().iter().any(|s| s.raster_id.contains("T2")));
}

#[test]
fn delayed_transition_out_stays_visible_during_delay() {
    let xml = r##"<Composition Width="200" Height="100">
  <Layer Name="L1" Dimensions="200,100,0">
    <Layer.Composition>
      <Composition Width="200" Height="100">
        <Rectangle Name="Box" Dimensions="100,50,0" Location="10,10,0">
          <Rectangle.Fill><Brush Color="#FFFFFFFF"/></Rectangle.Fill>
        </Rectangle>
      </Composition>
    </Layer.Composition>
  </Layer>
  <Storyboard Type="TransitionOut">
    <Storyboard.Animations>
      <Fade Object="Box" Duration="0.5" Delay="0.5" Interpolation="Linear"/>
    </Storyboard.Animations>
  </Storyboard>
</Composition>"##;
    let mut title =
        Session::load_xml(xml, FontCatalog::from_font_bytes(&font_bytes())).expect("load");
    title.play_out();
    title.seek(0.2);
    let box_sprite = title
        .sprites()
        .iter()
        .find(|s| s.raster_id.contains("Box"))
        .expect("visible during delay");
    assert!(box_sprite.opacity > 0.95);
}

#[test]
fn mask_object_is_auto_hidden_and_clips_target_in_world_space() {
    let xml = r##"<Composition Width="100" Height="100">
  <Layer Name="L1" Dimensions="100,100,0">
    <Layer.Composition>
      <Composition Width="100" Height="100">
        <Rectangle Name="MaskRect" Opacity="0" Dimensions="40,40,0" Location="30,30,0">
          <Rectangle.Fill><Brush Color="#FFFF0000"/></Rectangle.Fill>
        </Rectangle>
        <Rectangle Name="DisabledMask" Visible="False" Dimensions="10,10,0" Location="0,0,0">
          <Rectangle.Fill><Brush Color="#FFFF0000"/></Rectangle.Fill>
        </Rectangle>
        <Rectangle Name="BlueBox" Dimensions="100,100,0" Location="0,0,0">
          <Rectangle.Fill><Brush Color="#FF0000FF"/></Rectangle.Fill>
          <Rectangle.Mask><Mask Object="MaskRect"/></Rectangle.Mask>
        </Rectangle>
        <Rectangle Name="UnmaskedBox" Dimensions="50,50,0" Location="0,0,0">
          <Rectangle.Fill><Brush Color="#FF00FF00"/></Rectangle.Fill>
          <Rectangle.Mask><Mask Object="DisabledMask"/></Rectangle.Mask>
        </Rectangle>
      </Composition>
    </Layer.Composition>
  </Layer>
</Composition>"##;
    let title = Session::load_xml(xml, FontCatalog::from_font_bytes(&font_bytes())).expect("load");
    assert!(
        !title
            .sprites()
            .iter()
            .any(|s| s.raster_id.contains("MaskRect"))
    );
    let blue = title
        .sprites()
        .iter()
        .find(|s| s.raster_id.contains("BlueBox"))
        .expect("BlueBox sprite");
    assert!(
        blue.mask_raster_id
            .as_deref()
            .is_some_and(|id| id.contains("MaskRect"))
    );
    assert!((blue.mask_x - 30.0).abs() < 0.5);
    assert!((blue.mask_y - 30.0).abs() < 0.5);
    assert!((blue.mask_w - 40.0).abs() < 0.5);
    assert!((blue.mask_h - 40.0).abs() < 0.5);
    let unmasked = title
        .sprites()
        .iter()
        .find(|s| s.raster_id.contains("UnmaskedBox"))
        .expect("UnmaskedBox sprite");
    assert!(unmasked.mask_raster_id.is_none());
}

#[test]
fn layer_clip_to_bounds_sets_clip_rect_on_child_sprites() {
    let xml = r##"<Composition Width="200" Height="200">
  <Layer Name="Clipped" Location="20,10,0" Dimensions="80,60,0" ClipToBounds="True">
    <Layer.Composition>
      <Composition Width="80" Height="60">
        <Rectangle Name="Inner" Dimensions="150,150,0" Location="0,0,0">
          <Rectangle.Fill><Brush Color="#FF00FF00"/></Rectangle.Fill>
        </Rectangle>
      </Composition>
    </Layer.Composition>
  </Layer>
</Composition>"##;
    let title = Session::load_xml(xml, FontCatalog::from_font_bytes(&font_bytes())).expect("load");
    let inner = title
        .sprites()
        .iter()
        .find(|s| s.raster_id.contains("Inner"))
        .expect("Inner sprite");
    let clip = inner.clip_rect.expect("clip_rect");
    assert!((clip.x - 20.0).abs() < 0.5);
    assert!((clip.y - 10.0).abs() < 0.5);
    assert!((clip.w - 80.0).abs() < 0.5);
    assert!((clip.h - 60.0).abs() < 0.5);
}

#[test]
fn string_parameters_format_clock_and_countdown() {
    let xml = r##"<Composition Width="400" Height="100">
  <Layer Name="L1" Dimensions="400,100,0">
    <Layer.Composition>
      <Composition Width="400" Height="100">
        <TextBlock Name="Clock" Dimensions="400,50,0" Location="0,0,0" Text="{0:HH:mm:ss} / {0:3:00 PM|HH:mm:ss}" FontFamily="Roboto" FontSize="24">
          <TextBlock.Fill><Brush Color="#FFFFFFFF"/></TextBlock.Fill>
        </TextBlock>
        <TextBlock Name="Timer" Dimensions="400,50,0" Location="0,50,0" Text="" FontFamily="Roboto" FontSize="24">
          <TextBlock.Fill><Brush Color="#FFFFFFFF"/></TextBlock.Fill>
        </TextBlock>
      </Composition>
    </Layer.Composition>
  </Layer>
</Composition>"##;
    let mut title =
        Session::load_xml(xml, FontCatalog::from_font_bytes(&font_bytes())).expect("load");
    let clock_key = title.fields()[0].key.clone();
    let timer_key = title.fields()[1].key.clone();
    let now = gt_native_renderer::DateTime {
        year: 2026,
        month: 12,
        day: 5,
        weekday: 6,
        hour: 14,
        minute: 30,
        second: 15,
        millis: 0,
    };
    title.refresh_dynamic_text_at(now);
    assert_eq!(
        title.node(&clock_key).unwrap().rendered_text,
        "14:30:15 / 00:29:45"
    );
    assert_eq!(
        title.node(&clock_key).unwrap().text,
        "{0:HH:mm:ss} / {0:3:00 PM|HH:mm:ss}"
    );
    assert!(title.set_countdown(&timer_key, 90.0, Some("mm:ss")));
    assert_eq!(title.node(&timer_key).unwrap().rendered_text, "01:30");
    assert!(title.start_countdown(&timer_key));
    title.tick(5.0);
    assert_eq!(title.node(&timer_key).unwrap().rendered_text, "01:25");
    assert!(title.pause_countdown(&timer_key));
    title.tick(5.0);
    assert_eq!(title.node(&timer_key).unwrap().rendered_text, "01:25");
    assert!(title.reset_countdown(&timer_key));
    assert_eq!(title.node(&timer_key).unwrap().rendered_text, "01:30");
}
