//! How busy the hub's machine is, read again every 4 s while the page is in view.

use super::client::{page_hidden, spawn, use_session};
use super::settings::rows_of;
use super::ui;
use leptos::prelude::*;
use serde_json::Value;

const POLL: std::time::Duration = std::time::Duration::from_secs(4);
const NOT_AVAILABLE: &str = "not available";

/// One part of the machine: its name, its numbers in words, and how full it is in percent.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    name: String,
    text: String,
    percent: Option<u64>,
}

impl Part {
    fn missing(name: &str) -> Part {
        Part {
            name: name.to_owned(),
            text: NOT_AVAILABLE.to_owned(),
            percent: None,
        }
    }

    fn of_size(name: &str, size: &Value) -> Part {
        let (Some(text), Some(used), Some(total)) = (
            size_text(size),
            size["used"].as_f64(),
            size["total"].as_f64(),
        ) else {
            return Part::missing(name);
        };
        let percent = (used * 100.0 / total).round() as u64;
        Part {
            name: name.to_owned(),
            text: format!("{text}, {percent}%"),
            percent: Some(percent),
        }
    }
}

/// `9.8 of 15.6 GiB`
fn size_text(size: &Value) -> Option<String> {
    let gib = |v: &Value| v.as_f64().map(|n| n / f64::from(1 << 30));
    let (used, total) = (gib(&size["used"])?, gib(&size["total"])?);
    Some(format!("{used:.1} of {total:.1} GiB"))
}

fn parts(stats: &Value) -> Vec<Part> {
    let cpu = match stats["cpu"]["percent"].as_u64() {
        Some(p) => Part {
            name: "CPU".to_owned(),
            text: format!("{p}%"),
            percent: Some(p),
        },
        None => Part::missing("CPU"),
    };
    let gpus = rows_of(&stats["gpus"]);
    let gpu = |(i, g): (usize, &Value)| {
        let name = match gpus.len() {
            1 => "GPU".to_owned(),
            _ => format!("GPU {}", i + 1),
        };
        match (g["percent"].as_u64(), size_text(g)) {
            (Some(p), Some(memory)) => Part {
                name,
                text: format!("{p}%, memory {memory}"),
                percent: Some(p),
            },
            _ => Part::missing(&name),
        }
    };
    let mut all = vec![cpu, Part::of_size("Memory", &stats["memory"])];
    if gpus.is_empty() {
        all.push(Part::missing("GPU"));
    }
    all.extend(gpus.iter().enumerate().map(gpu));
    all.push(Part::of_size("Disk (hub folder)", &stats["disk"]));
    all
}

/// The "Hub resources" card.
#[component]
pub fn Resources() -> impl IntoView {
    let session = use_session();
    let stats = RwSignal::new(Value::Null);
    let problem = RwSignal::new(None::<String>);
    let read = move || {
        if page_hidden() {
            return;
        }
        spawn(async move {
            // The page may be gone when the answer comes.
            match session.get("/api/resources").await {
                Ok(v) => {
                    let _ = stats.try_set(v);
                    let _ = problem.try_set(None);
                }
                Err(e) => {
                    let _ = problem.try_set(Some(format!("Not updated: {e}")));
                }
            }
        });
    };
    Effect::new(move |_| {
        read();
        if let Ok(h) = set_interval_with_handle(read, POLL) {
            on_cleanup(move || h.clear());
        }
    });
    ui! {
        <section id="resources" class="card p-4 flex flex-col gap-3" aria-label="Hub resources">
            <h2 class="m-0 text-sm font-semibold">"Hub resources"</h2>
            {move || stats.with(list)}
            {move || problem.get().map(|p| ui! { <p class="m-0 text-xs text-muted" role="status">{p}</p> })}
        </section>
    }
    .into_any()
}

fn list(stats: &Value) -> AnyView {
    if stats.is_null() {
        return ui! { <p class="m-0 label">"Reading…"</p> }.into_any();
    }
    let rows = parts(stats)
        .into_iter()
        .map(|p| {
            let meter = p.percent.map(|n| {
                let label = format!("{} use", p.name);
                ui! { <progress class="session-meter" max="100" value=n.min(100).to_string() aria-label=label></progress> }
            });
            ui! {
                <li>
                    <div class="flex flex-wrap justify-between gap-2 text-sm"><span>{p.name}</span><span class="text-muted">{p.text}</span></div>
                    {meter}
                </li>
            }
        })
        .collect_view();
    let host = stats["host"]
        .as_str()
        .map(|h| ui! { <p class="m-0 text-xs text-muted">{format!("This machine: {h}")}</p> });
    ui! { <ul class="m-0 p-0 list-none flex flex-col gap-2">{rows}</ul>{host} }.into_any()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GIB: u64 = 1 << 30;

    fn texts(stats: &Value) -> Vec<(String, String)> {
        parts(stats).into_iter().map(|p| (p.name, p.text)).collect()
    }

    /// AC17: without a GPU the other three still show.
    #[test]
    fn parts_without_a_gpu_show_the_other_three() {
        let stats = json!({"cpu": {"percent": 34}, "gpus": null,
            "memory": {"used": 4 * GIB, "total": 16 * GIB},
            "disk": {"used": GIB, "total": 100 * GIB}});
        let want = [
            ("CPU", "34%"),
            ("Memory", "4.0 of 16.0 GiB, 25%"),
            ("GPU", "not available"),
            ("Disk (hub folder)", "1.0 of 100.0 GiB, 1%"),
        ];
        assert_eq!(texts(&stats), want.map(|(n, t)| (n.into(), t.into())));
    }

    #[test]
    fn parts_name_each_gpu_and_say_what_is_missing() {
        let gpu = json!({"percent": 12, "used": 2 * GIB, "total": 8 * GIB});
        let got = texts(&json!({"gpus": [gpu, gpu]}));
        assert_eq!(got[0], ("CPU".into(), "not available".into()));
        assert_eq!(got[1], ("Memory".into(), "not available".into()));
        assert_eq!(got[2].0, "GPU 1");
        assert_eq!(
            got[3],
            ("GPU 2".into(), "12%, memory 2.0 of 8.0 GiB".into())
        );
        assert_eq!(got[4].1, "not available");
    }
}
