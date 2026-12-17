//! The vendored Chart.js 4.6.2 (`/chart.umd.min.js`, global `Chart`), driven from Rust. Configs are
//! built as JSON and passed through `JSON.parse` (no eval); the two callbacks are Rust closures.

use serde_json::Value;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

#[wasm_bindgen]
extern "C" {
    type Chart;
    #[wasm_bindgen(constructor, catch)]
    fn new(canvas: &HtmlCanvasElement, config: &JsValue) -> Result<Chart, JsValue>;
    #[wasm_bindgen(method)]
    fn destroy(this: &Chart);
}

type Callback = Closure<dyn Fn(JsValue) -> JsValue>;

/// A drawn chart and the callbacks it holds; destroyed when dropped.
pub struct Drawn {
    chart: Chart,
    _callbacks: Vec<Callback>,
}

impl Drop for Drawn {
    fn drop(&mut self) {
        self.chart.destroy();
    }
}

/// A CSS custom property of `<html>` (the colours live in the stylesheet).
pub fn css_var(name: &str) -> String {
    web_sys::window()
        .and_then(|w| Some((w.clone(), w.document()?.document_element()?)))
        .and_then(|(w, el)| w.get_computed_style(&el).ok().flatten())
        .and_then(|s| s.get_property_value(name).ok())
        .map(|v| v.trim().to_owned())
        .unwrap_or_default()
}

/// `#rrggbb` with an alpha, as `rgba(…)`.
pub fn rgba(hex: &str, alpha: f64) -> String {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    format!(
        "rgba({},{},{},{alpha})",
        (n >> 16) & 255,
        (n >> 8) & 255,
        n & 255
    )
}

fn get(v: &JsValue, path: &[&str]) -> JsValue {
    path.iter().fold(v.clone(), |o, k| {
        js_sys::Reflect::get(&o, &JsValue::from_str(k)).unwrap_or(JsValue::UNDEFINED)
    })
}

fn set(v: &JsValue, path: &[&str], key: &str, value: &JsValue) {
    let _ = js_sys::Reflect::set(&get(v, path), &JsValue::from_str(key), value);
}

/// Draws `config` on `canvas` (none when Chart.js did not load). `format` labels the y axis and
/// the tooltip values when given.
pub fn draw(
    canvas: &HtmlCanvasElement,
    config: &Value,
    format: Option<fn(f64) -> String>,
) -> Option<Drawn> {
    let has_chart =
        js_sys::Reflect::has(&js_sys::global(), &JsValue::from_str("Chart")).unwrap_or(false);
    if !has_chart {
        return None;
    }
    let cfg = js_sys::JSON::parse(&config.to_string()).ok()?;
    let mut callbacks = Vec::new();
    if let Some(f) = format {
        let tick: Callback =
            Closure::new(move |v: JsValue| JsValue::from_str(&f(v.as_f64().unwrap_or(0.0))));
        let label: Callback = Closure::new(move |c: JsValue| {
            let name = get(&c, &["dataset", "label"])
                .as_string()
                .unwrap_or_default();
            let y = get(&c, &["parsed", "y"]).as_f64().unwrap_or(0.0);
            JsValue::from_str(&format!("{name}: {}", f(y.round())))
        });
        set(
            &cfg,
            &["options", "scales", "y", "ticks"],
            "callback",
            tick.as_ref(),
        );
        set(
            &cfg,
            &["options", "plugins", "tooltip", "callbacks"],
            "label",
            label.as_ref(),
        );
        callbacks.extend([tick, label]);
    }
    let chart = Chart::new(canvas, &cfg).ok()?;
    Some(Drawn {
        chart,
        _callbacks: callbacks,
    })
}
