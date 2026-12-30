//! An SVG that names another picture is drawn without it: GPUI's renderer, as it is patched in
//! `vendor/`, opens no file.

use gpui_kit::{Image, ImageFormat, TestAppContext};

/// One red pixel.
const RED: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR42mP4z8AAAAMBAQD3A0FDAAAAAElFTkSuQmCC";

/// Whether an SVG that shows the picture at `address` draws anything.
fn draws(cx: &mut TestAppContext, address: &str) -> bool {
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\">\
         <image width=\"8\" height=\"8\" href=\"{address}\"/></svg>"
    );
    let image = Image::from_bytes(ImageFormat::Svg, svg.into_bytes());
    let drawn = cx
        .update(|cx| image.to_image_data(cx.svg_renderer()))
        .expect("the SVG is drawn");
    let pixels = drawn.as_bytes(0).expect("its one frame");
    pixels.iter().any(|&byte| byte != 0)
}

#[gpui_kit::test]
fn an_svg_opens_no_file(cx: &mut TestAppContext) {
    let picture = glint_platform::temp::run_dir("glint-ui-svg").with_extension("png");
    let red = data_url::forgiving_base64::decode_to_vec(RED.as_bytes()).expect("base64");
    std::fs::write(&picture, red).expect("the picture");

    // One written into the SVG is drawn, so the file is a picture that would be.
    assert!(draws(cx, &format!("data:image/png;base64,{RED}")));
    assert!(!draws(cx, &picture.display().to_string()));

    std::fs::remove_file(&picture).ok();
}
