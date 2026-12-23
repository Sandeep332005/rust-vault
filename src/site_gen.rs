use std::path::Path;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

const HELP_CSS: &str = r#"@font-face{font-family:"Space Grotesk";font-weight:400 700;src:url(/assets/fonts/space-grotesk.woff2) format("woff2")}
@font-face{font-family:"Newsreader";font-weight:400 600;src:url(/assets/fonts/newsreader.woff2) format("woff2")}
@font-face{font-family:"Space Mono";font-weight:400;src:url(/assets/fonts/space-mono.woff2) format("woff2")}
:root{--p:#7B0015;--bg:#FCF9F9;--low:#F6F3F3;--line:#E1BFBD;--text:#1B1B1C;--muted:#594140;--v:#FEDAD8}
@media (prefers-color-scheme:dark){:root{--p:#FFB3B1;--bg:#131314;--low:#1B1B1C;--line:#594140;--text:#E4E2E2;--muted:#E1BFBD;--v:#594140}}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:17px/1.6 "Newsreader",Georgia,serif}
header{position:sticky;top:0;display:flex;align-items:center;gap:12px;padding:10px 24px;background:var(--low);border-bottom:1px solid var(--line);font-family:"Space Grotesk",system-ui,sans-serif}
header svg{width:28px;height:28px}header b{font-size:15px}header span{color:var(--muted);font-size:12px}
.wrap{display:flex;max-width:1080px;margin:0 auto}
nav{position:sticky;top:49px;align-self:flex-start;width:220px;flex:none;padding:24px 12px;font:13px/1.4 "Space Grotesk",system-ui,sans-serif}
nav a{display:block;padding:5px 10px;border-radius:4px;color:var(--muted);text-decoration:none}nav a:hover{background:var(--v);color:var(--p)}
main{flex:1;min-width:0;padding:16px 32px 80px}
h1,h2,h3{font-family:"Space Grotesk",system-ui,sans-serif;letter-spacing:-.01em;line-height:1.25}
h1{font-size:30px;margin:12px 0 6px}h2{font-size:21px;margin:40px 0 8px;padding-top:8px;border-top:1px solid var(--line)}h3{font-size:16px;color:var(--p);margin:20px 0 4px}
code,kbd{font:13px "Space Mono",ui-monospace,monospace;background:var(--low);border:1px solid var(--line);border-radius:4px;padding:1px 5px}
table{border-collapse:collapse;width:100%;font:14px/1.4 "Space Grotesk",system-ui,sans-serif}td,th{text-align:left;padding:7px 10px;border-bottom:1px solid var(--line)}th{color:var(--muted);font-weight:600}
.lead{color:var(--muted);margin-top:0}
@media (max-width:760px){nav{display:none}main{padding:16px}}"#;

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Renders Markdown (such as `docs/help.md`) into the standalone offline help HTML page.
/// Uses `pulldown-cmark` so the help page reuses the same Markdown engine as the vault publisher.
pub fn render_help_html(markdown: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_HEADING_ATTRIBUTES);

    let parser = Parser::new_ext(markdown, opts);
    let mut toc: Vec<(String, String)> = Vec::new();
    let mut events: Vec<Event<'_>> = Vec::new();
    let mut cur_heading: Option<(HeadingLevel, Option<String>, String)> = None;
    let mut pending_heading_events: Vec<Event<'_>> = Vec::new();
    let mut first_para_after_h1 = false;
    let mut seen_h1 = false;

    for ev in parser {
        match ev {
            Event::Start(Tag::Heading { level, id, classes, attrs }) => {
                let explicit_id = id.map(|s| s.to_string());
                cur_heading = Some((level, explicit_id, String::new()));
                pending_heading_events.clear();
                let _ = (classes, attrs);
            }
            Event::End(TagEnd::Heading(level)) => {
                if let Some((_, explicit_id, text)) = cur_heading.take() {
                    let id = explicit_id.unwrap_or_else(|| slugify(&text));
                    if matches!(level, HeadingLevel::H1 | HeadingLevel::H2) {
                        toc.push((id.clone(), text.clone()));
                    }
                    let tag = match level {
                        HeadingLevel::H1 => "h1",
                        HeadingLevel::H2 => "h2",
                        HeadingLevel::H3 => "h3",
                        HeadingLevel::H4 => "h4",
                        HeadingLevel::H5 => "h5",
                        HeadingLevel::H6 => "h6",
                    };
                    if level == HeadingLevel::H1 && !seen_h1 {
                        seen_h1 = true;
                        first_para_after_h1 = true;
                    }
                    events.push(Event::Html(format!("<{tag} id=\"{}\">", esc_html(&id)).into()));
                    events.append(&mut pending_heading_events);
                    events.push(Event::Html(format!("</{tag}>\n").into()));
                }
            }
            Event::Start(Tag::Paragraph) if first_para_after_h1 => {
                first_para_after_h1 = false;
                events.push(Event::Html("<p class=\"lead\">".into()));
            }
            Event::End(TagEnd::Paragraph) => {
                events.push(Event::End(TagEnd::Paragraph));
            }
            other => {
                if let Some((_, _, ref mut text)) = cur_heading {
                    if let Event::Text(ref t) | Event::Code(ref t) = other {
                        text.push_str(t);
                    }
                    pending_heading_events.push(other);
                } else {
                    events.push(other);
                }
            }
        }
    }

    // Balance `<p class="lead">` when pulldown-cmark emits End(Paragraph)
    let mut body = String::new();
    let mut open_lead = false;
    let mut filtered: Vec<Event<'_>> = Vec::with_capacity(events.len());
    for ev in events {
        match ev {
            Event::Html(ref h) if h.as_ref() == "<p class=\"lead\">" => {
                open_lead = true;
                filtered.push(ev);
            }
            Event::End(TagEnd::Paragraph) if open_lead => {
                open_lead = false;
                filtered.push(Event::Html("</p>\n".into()));
            }
            other => filtered.push(other),
        }
    }
    pulldown_cmark::html::push_html(&mut body, filtered.into_iter());

    let nav_links: String = toc
        .iter()
        .map(|(id, label)| format!("<a href=\"#{}\">{}</a>", esc_html(id), esc_html(label)))
        .collect();

    format!(
        "<!DOCTYPE html>\n\
<html lang=\"en\"><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<title>Rust Vault Help</title><link rel=\"icon\" href=\"/favicon.ico\">\n\
<style>\n{HELP_CSS}\n</style></head><body>\n\
<header>__LOGO__<b>Rust Vault Help</b><span>Built into the app: works offline</span></header>\n\
<div class=\"wrap\"><nav>\n{nav_links}\n</nav><main>\n{body}</main></div></body></html>\n"
    )
}

pub fn build_help(input_md: &Path, out_html: &Path) -> crate::error::Result<()> {
    let md = std::fs::read_to_string(input_md)?;
    let html = render_help_html(&md);
    if let Some(parent) = out_html.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out_html, html)?;
    Ok(())
}

// ─── Landing site generator (`site/index.html`) ──────────────────────────────

struct FeatureSection {
    id: Option<&'static str>,
    flip: bool,
    eyebrow: &'static str,
    title_html: &'static str,
    body_html: &'static str,
    bullets: &'static [&'static str],
    image: &'static str,
    image_alt: &'static str,
}

struct FeatureCard {
    icon_svg: &'static str,
    title: &'static str,
    desc: &'static str,
}

struct PlatformCard {
    icon_svg: &'static str,
    name: &'static str,
    meta_html: &'static str,
    label: &'static str,
    href: &'static str,
    primary: bool,
}

const FEATURES: &[FeatureSection] = &[
    FeatureSection {
        id: Some("features"),
        flip: false,
        eyebrow: "Plain files",
        title_html: "Your notes outlive <em>any app.</em>",
        body_html: "Every note is a <code>.md</code> file in a folder on your disk. Open them in any editor, back them up however you like, keep them in git. If you stop using Rust Vault tomorrow, you lose nothing.",
        bullets: &[
            "Bring an existing Markdown vault: its settings are imported, the originals left untouched",
            "Renames and moves rewrite every link across the vault",
            "Optional git sync to a remote that you choose",
        ],
        image: "img/live-preview.png",
        image_alt: "Live Preview rendering a callout, bold, highlights and links as you type",
    },
    FeatureSection {
        id: None,
        flip: true,
        eyebrow: "Links &amp; graph",
        title_html: "See how your <em>ideas connect.</em>",
        body_html: "Type <code>[[</code> to link two thoughts. Backlinks show every note that points here, and the graph draws your whole vault: clusters, orphans and the paths between them.",
        bullets: &[
            "Wikilinks with aliases, headings and blocks",
            "Linked and unlinked mentions in the sidebar",
            "A local graph that follows the note you're on",
        ],
        image: "img/graph.jpg",
        image_alt: "The graph view with vault statistics",
    },
    FeatureSection {
        id: None,
        flip: false,
        eyebrow: "Bases",
        title_html: "Turn notes into a <em>database.</em>",
        body_html: "A base shows notes as a table, cards, a list or a map, built from their properties. Filter, sort, group, add formulas and summaries. Edit a cell and the note's front matter changes with it.",
        bullets: &[
            "Table, cards, list and map views",
            "Formulas, summaries and grouping",
            "Writes only the property you change",
        ],
        image: "img/bases.jpg",
        image_alt: "A base listing notes with tags and status",
    },
];

const CARDS: &[FeatureCard] = &[
    FeatureCard {
        icon_svg: r#"<path d="M4 20h4l10-10-4-4L4 16v4zM13 7l4 4"/>"#,
        title: "Live Preview",
        desc: "Formatting appears as you type; Markdown shows only around your cursor. Callouts, tables, embeds, slash commands.",
    },
    FeatureCard {
        icon_svg: r#"<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/><path d="M10 6.5h4a3 3 0 0 1 3 3V14"/>"#,
        title: "Canvas",
        desc: "An endless board of text, note, file and link cards joined by arrows, for thinking spatially.",
    },
    FeatureCard {
        icon_svg: r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M12 4v16M3 9h9"/>"#,
        title: "Tabs &amp; panes",
        desc: "Drag tabs between panes, split right or down, stack tabs, and keep a graph open beside your writing.",
    },
    FeatureCard {
        icon_svg: r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>"#,
        title: "Search everything",
        desc: "Full-text search with tantivy, Go to file for notes, tags and commands, and a command palette for the rest.",
    },
    FeatureCard {
        icon_svg: r#"<path d="M9 3h6M10 3v6L5 19a1 1 0 0 0 .9 1.5h12.2A1 1 0 0 0 19 19l-5-10V3"/>"#,
        title: "Sandbox vault",
        desc: "A throwaway vault of example notes for trying anything. Created fresh, deleted when you leave.",
    },
    FeatureCard {
        icon_svg: r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>"#,
        title: "Light &amp; dark",
        desc: "Two interface styles, light and dark schemes, your accent colour, bundled fonts and icons.",
    },
];

const APPLE_SVG: &str = r#"<svg class="os" viewBox="0 0 24 24" fill="currentColor"><path d="M16.37 12.6c-.02-2.2 1.8-3.26 1.88-3.31-1.02-1.5-2.62-1.7-3.19-1.72-1.36-.14-2.65.8-3.34.8-.69 0-1.75-.78-2.88-.76-1.48.02-2.85.86-3.61 2.19-1.54 2.67-.39 6.62 1.11 8.79.73 1.06 1.6 2.25 2.75 2.2 1.1-.04 1.52-.71 2.85-.71 1.33 0 1.71.71 2.88.69 1.19-.02 1.94-1.08 2.66-2.14.84-1.23 1.19-2.42 1.21-2.48-.03-.01-2.32-.89-2.34-3.55zM14.18 6.13c.61-.74 1.02-1.76.91-2.78-.88.04-1.94.59-2.57 1.32-.56.65-1.06 1.69-.93 2.69.98.08 1.98-.5 2.59-1.23z"/></svg>"#;
const ANDROID_SVG: &str = r#"<svg class="os" viewBox="0 0 24 24" fill="currentColor"><path d="M17.6 9.48 19.44 6.3a.38.38 0 0 0-.66-.38l-1.87 3.23a11.4 11.4 0 0 0-9.82 0L5.22 5.92a.38.38 0 1 0-.66.38L6.4 9.48A10.8 10.8 0 0 0 1 18h22a10.8 10.8 0 0 0-5.4-8.52zM7 15.25a1.25 1.25 0 1 1 0-2.5 1.25 1.25 0 0 1 0 2.5zm10 0a1.25 1.25 0 1 1 0-2.5 1.25 1.25 0 0 1 0 2.5z"/></svg>"#;
const TERM_SVG: &str = r#"<svg class="os" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="4" width="18" height="14" rx="2"/><path d="m7 9 3 2.5L7 14M12 14h5"/></svg>"#;
const GH_SVG: &str = r#"<svg class="os" viewBox="0 0 24 24" fill="currentColor"><path d="M12 .5a11.5 11.5 0 0 0-3.64 22.41c.58.1.79-.25.79-.56v-2c-3.2.7-3.88-1.37-3.88-1.37-.52-1.33-1.28-1.69-1.28-1.69-1.05-.71.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.77 2.7 1.26 3.36.96.1-.75.4-1.26.73-1.55-2.55-.29-5.24-1.28-5.24-5.69 0-1.26.45-2.28 1.19-3.09-.12-.29-.52-1.46.11-3.05 0 0 .97-.31 3.17 1.18a11 11 0 0 1 5.78 0c2.2-1.49 3.17-1.18 3.17-1.18.63 1.59.23 2.76.11 3.05.74.81 1.19 1.83 1.19 3.09 0 4.42-2.7 5.39-5.26 5.68.41.36.78 1.06.78 2.14v3.17c0 .31.21.67.8.56A11.5 11.5 0 0 0 12 .5z"/></svg>"#;

const PLATFORMS: &[PlatformCard] = &[
    PlatformCard {
        icon_svg: APPLE_SVG,
        name: "macOS",
        meta_html: "Apple silicon · macOS 12+<br>.dmg · 5.9 MB",
        label: "Download",
        href: "https://github.com/Sandeep332005/rust-vault/releases/latest",
        primary: true,
    },
    PlatformCard {
        icon_svg: ANDROID_SVG,
        name: "Android",
        meta_html: "Android 8.0+ · 64-bit<br>.apk · 5.2 MB",
        label: "Download",
        href: "https://github.com/Sandeep332005/rust-vault/releases/latest",
        primary: true,
    },
    PlatformCard {
        icon_svg: TERM_SVG,
        name: "Windows &amp; Linux",
        meta_html: "Windows 10+ 64-bit · .zip<br>Linux x86_64 or arm64 · .tar.gz",
        label: "Download",
        href: "https://github.com/Sandeep332005/rust-vault/releases/latest",
        primary: true,
    },
    PlatformCard {
        icon_svg: GH_SVG,
        name: "Source",
        meta_html: "Rust 2024 · MIT<br>tests on every push",
        label: "GitHub",
        href: "https://github.com/Sandeep332005/rust-vault",
        primary: false,
    },
];

const SITE_CSS: &str = r#"@font-face{font-family:"Space Grotesk";font-weight:300 700;font-display:swap;src:url(fonts/space-grotesk.woff2) format("woff2")}
@font-face{font-family:"Newsreader";font-weight:300 700;font-display:swap;src:url(fonts/newsreader.woff2) format("woff2")}
@font-face{font-family:"Newsreader";font-style:italic;font-weight:300 700;font-display:swap;src:url(fonts/newsreader-italic.woff2) format("woff2")}
@font-face{font-family:"Space Mono";font-weight:400;font-display:swap;src:url(fonts/space-mono.woff2) format("woff2")}
:root{--bg:#131314;--bg2:#1B1B1C;--bg3:#232324;--line:#3A2E2E;--text:#ECE7E6;--muted:#B9A9A8;--faint:#8D7A79;--crimson:#7B0015;--crimson2:#9E1C28;--rose:#FFB3B1;--glow:rgba(158,28,40,.45);--ui:"Space Grotesk",system-ui,-apple-system,sans-serif;--serif:"Newsreader",Georgia,serif;--mono:"Space Mono",ui-monospace,monospace}
*{box-sizing:border-box}html{scroll-behavior:smooth}body{margin:0;background:var(--bg);color:var(--text);font:17px/1.6 var(--ui);-webkit-font-smoothing:antialiased}a{color:inherit}img{max-width:100%;display:block}.wrap{max-width:1180px;margin:0 auto;padding:0 28px}
nav{position:sticky;top:0;z-index:20;background:rgba(19,19,20,.78);backdrop-filter:saturate(1.4) blur(14px);border-bottom:1px solid rgba(255,255,255,.06)}nav .wrap{display:flex;align-items:center;gap:28px;height:64px}.brand{display:flex;align-items:center;gap:10px;font-weight:700;letter-spacing:-.01em;text-decoration:none;font-size:18px}.brand svg{width:30px;height:30px}nav .links{display:flex;gap:24px;margin-left:auto;font-size:15px;color:var(--muted)}nav .links a{text-decoration:none}nav .links a:hover{color:var(--text)}
.btn{display:inline-flex;align-items:center;gap:10px;padding:12px 22px;border-radius:10px;font-weight:600;font-size:16px;text-decoration:none;border:1px solid transparent;transition:transform .15s,filter .15s,background .15s}.btn:hover{transform:translateY(-1px);filter:brightness(1.1)}.btn-primary{background:linear-gradient(180deg,var(--crimson2),var(--crimson));color:#fff;border-color:#B43A44;box-shadow:0 10px 30px -10px var(--glow)}.btn-ghost{background:rgba(255,255,255,.04);border-color:rgba(255,255,255,.12);color:var(--text)}.btn-sm{padding:8px 14px;font-size:14px;border-radius:8px}.btn svg{width:18px;height:18px}
.hero{position:relative;overflow:hidden;padding:96px 0 40px;text-align:center}.hero::before{content:"";position:absolute;inset:-30% -10% auto;height:760px;background:radial-gradient(closest-side,rgba(158,28,40,.38),transparent 70%);pointer-events:none}.hero .logo{width:112px;height:112px;margin:0 auto 28px;filter:drop-shadow(0 18px 40px rgba(158,28,40,.55));animation:float 6s ease-in-out infinite}@keyframes float{50%{transform:translateY(-8px)}}h1{font-size:clamp(42px,7vw,84px);line-height:1.02;letter-spacing:-.035em;margin:0 0 20px;font-weight:700}h1 em{font-family:var(--serif);font-style:italic;font-weight:500;color:var(--rose);letter-spacing:-.02em}.lead{font-size:clamp(18px,2.1vw,22px);color:var(--muted);max-width:640px;margin:0 auto 34px;font-family:var(--serif)}.cta{display:flex;gap:12px;justify-content:center;flex-wrap:wrap}.cta-note{margin-top:14px;font-size:13px;color:var(--faint);font-family:var(--mono)}.shot{position:relative;margin:64px auto 0;max-width:1120px;border-radius:14px;overflow:hidden;border:1px solid rgba(255,255,255,.08);box-shadow:0 40px 120px -30px rgba(0,0,0,.8),0 0 0 1px rgba(158,28,40,.25)}.shot .bar{height:30px;background:#1E1E1F;display:flex;align-items:center;gap:7px;padding:0 12px}.shot .bar i{width:11px;height:11px;border-radius:50%;background:#3a3a3c}.shot .bar i:nth-child(1){background:#ff5f57}.shot .bar i:nth-child(2){background:#febc2e}.shot .bar i:nth-child(3){background:#28c840}
.size{padding:110px 0 90px}.eyebrow{font-family:var(--mono);font-size:13px;letter-spacing:.12em;text-transform:uppercase;color:var(--rose);margin:0 0 14px}h2{font-size:clamp(32px,4.4vw,54px);line-height:1.06;letter-spacing:-.03em;margin:0 0 18px;font-weight:700}h2 em{font-family:var(--serif);font-style:italic;font-weight:500;color:var(--rose)}.sub{color:var(--muted);font-family:var(--serif);font-size:20px;max-width:620px;margin:0}.size-grid{display:grid;grid-template-columns:1fr 1.25fr;gap:56px;align-items:center}.big{font-size:clamp(88px,13vw,168px);line-height:.9;font-weight:700;letter-spacing:-.05em;background:linear-gradient(180deg,#fff,var(--rose) 70%,var(--crimson2));-webkit-background-clip:text;background-clip:text;color:transparent;margin:10px 0 6px}.big-sub{font-size:clamp(20px,2.4vw,28px);font-weight:600;letter-spacing:-.01em;margin:0 0 30px;color:var(--text)}.bars{background:var(--bg2);border:1px solid var(--line);border-radius:16px;padding:30px 30px 22px}.bar-row{margin:0 0 22px}.bar-row .lbl{display:flex;justify-content:space-between;font-size:15px;margin-bottom:8px}.bar-row .lbl b{font-weight:600}.bar-row .lbl span{font-family:var(--mono);color:var(--muted);font-size:14px}.track{height:34px;border-radius:8px;background:rgba(255,255,255,.04);overflow:hidden;position:relative}.fill{height:100%;border-radius:8px;width:0;transition:width 1.6s cubic-bezier(.2,.8,.2,1)}.fill.rv{background:linear-gradient(90deg,var(--crimson),var(--rose));box-shadow:0 0 24px var(--glow)}.fill.ob{background:repeating-linear-gradient(135deg,#4a4458 0 10px,#423d4f 10px 20px)}.bars.in .fill.rv,.bars.in .fill.ob{width:var(--w)}.track .tag{position:absolute;left:12px;top:50%;transform:translateY(-50%);font:12px var(--mono);color:#fff;mix-blend-mode:difference}.foot{font-size:12.5px;color:var(--faint);margin-top:10px;font-family:var(--mono);line-height:1.5}.stats{display:grid;grid-template-columns:repeat(3,1fr);gap:14px;margin-top:26px}.stat{background:var(--bg2);border:1px solid var(--line);border-radius:12px;padding:16px 18px}.stat b{display:block;font-size:26px;letter-spacing:-.02em}.stat span{font-size:13px;color:var(--muted)}
.feature{padding:90px 0;border-top:1px solid rgba(255,255,255,.05)}.feature .grid{display:grid;grid-template-columns:1fr 1.35fr;gap:64px;align-items:center}.feature.flip .grid{grid-template-columns:1.35fr 1fr}.feature.flip .text{order:2}.feature p{color:var(--muted);font-family:var(--serif);font-size:19px;margin:0 0 18px}.feature ul{list-style:none;padding:0;margin:0;display:grid;gap:10px}.feature li{display:flex;gap:12px;align-items:flex-start;font-size:15.5px}.feature li::before{content:"";flex:none;width:8px;height:8px;margin-top:9px;border-radius:2px;background:var(--crimson2);transform:rotate(45deg);box-shadow:0 0 10px var(--glow)}.frame{border-radius:12px;overflow:hidden;border:1px solid rgba(255,255,255,.08);box-shadow:0 30px 80px -30px rgba(0,0,0,.8)}.frame.light{background:#fcf9f9}
.cards{display:grid;grid-template-columns:repeat(3,1fr);gap:18px;margin-top:44px}.card{background:linear-gradient(180deg,var(--bg2),var(--bg));border:1px solid var(--line);border-radius:14px;padding:24px}.card h3{margin:12px 0 6px;font-size:19px;letter-spacing:-.01em}.card p{margin:0;color:var(--muted);font-size:15px}.ico{width:38px;height:38px;border-radius:10px;display:grid;place-items:center;background:rgba(158,28,40,.18);border:1px solid rgba(255,179,177,.18);color:var(--rose)}.ico svg{width:20px;height:20px}
.term{background:#0E0E0F;border:1px solid var(--line);border-radius:12px;padding:20px 22px;font:14px/1.9 var(--mono);color:#d8d2d1;overflow:auto}.term .c{color:var(--faint)}.term .p{color:var(--rose)}
.download{padding:110px 0;text-align:center;position:relative;overflow:hidden}.download::before{content:"";position:absolute;left:50%;top:40%;width:900px;height:600px;transform:translate(-50%,-50%);background:radial-gradient(closest-side,rgba(158,28,40,.28),transparent);pointer-events:none}.platforms{display:grid;grid-template-columns:repeat(4,1fr);gap:16px;margin:44px auto 0;max-width:1040px;position:relative}.plat{background:var(--bg2);border:1px solid var(--line);border-radius:14px;padding:26px 20px;text-align:center;display:flex;flex-direction:column;align-items:center;gap:8px}.plat svg.os{width:36px;height:36px;color:var(--text)}.plat h3{margin:6px 0 0;font-size:19px}.plat .meta{font:12.5px var(--mono);color:var(--faint);min-height:36px}.plat .btn{margin-top:auto;width:100%;justify-content:center}
footer{border-top:1px solid rgba(255,255,255,.06);padding:44px 0 60px;color:var(--faint);font-size:14px}footer .wrap{display:flex;gap:24px;align-items:center;flex-wrap:wrap}footer .brand{color:var(--text);font-size:16px}footer .brand svg{width:24px;height:24px}footer .sp{flex:1}footer a{text-decoration:none}footer a:hover{color:var(--text)}
.reveal{opacity:0;transform:translateY(22px);transition:opacity .8s ease,transform .8s ease}.reveal.in{opacity:1;transform:none}
@media (prefers-reduced-motion:reduce){.reveal{opacity:1;transform:none;transition:none}.hero .logo{animation:none}.fill{transition:none}}
@media (max-width:900px){nav .links{display:none}.size-grid,.feature .grid,.feature.flip .grid{grid-template-columns:1fr;gap:34px}.feature.flip .text{order:0}.cards,.platforms{grid-template-columns:1fr 1fr}.stats{grid-template-columns:1fr 1fr 1fr}}
@media (max-width:560px){.cards,.platforms{grid-template-columns:1fr}.stats{grid-template-columns:1fr}}"#;

pub fn render_site_html() -> String {
    let (done, total) = crate::coverage::totals();
    let mut features_html = String::new();
    for f in FEATURES {
        let id_attr = f.id.map(|id| format!(" id=\"{id}\"")).unwrap_or_default();
        let cls = if f.flip { "feature flip" } else { "feature" };
        let bullets: String = f.bullets.iter().map(|b| format!("<li>{b}</li>")).collect();
        features_html.push_str(&format!(
            "<section class=\"{cls}\"{id_attr}><div class=\"wrap\"><div class=\"grid\">\
<div class=\"text reveal\"><p class=\"eyebrow\">{}</p><h2>{}</h2><p>{}</p><ul>{bullets}</ul></div>\
<div class=\"frame reveal light\"><img src=\"{}\" alt=\"{}\" loading=\"lazy\"></div>\
</div></div></section>\n",
            f.eyebrow, f.title_html, f.body_html, f.image, f.image_alt
        ));
    }

    let cards_html: String = CARDS
        .iter()
        .map(|c| {
            format!(
                "<div class=\"card reveal\"><div class=\"ico\"><svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\">{}</svg></div><h3>{}</h3><p>{}</p></div>",
                c.icon_svg, c.title, c.desc
            )
        })
        .collect();

    let platforms_html: String = PLATFORMS
        .iter()
        .map(|p| {
            let btn_cls = if p.primary { "btn btn-primary" } else { "btn btn-ghost" };
            format!(
                "<div class=\"plat reveal\">{}<h3>{}</h3><div class=\"meta\">{}</div><a class=\"{btn_cls}\" href=\"{}\">{}</a></div>",
                p.icon_svg, p.name, p.meta_html, p.href, p.label
            )
        })
        .collect();

    let apple_btn = APPLE_SVG.replace("class=\"os\" ", "");
    let gh_btn = GH_SVG.replace("class=\"os\" ", "");

    format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<title>Rust Vault: your notes, as plain files, in one small app</title>\n\
<meta name=\"description\" content=\"Rust Vault is a local-first Markdown knowledge base written in Rust: links, graph, bases, canvas and maps over a folder of plain files. 10.5 MB on disk.\">\n\
<meta property=\"og:title\" content=\"Rust Vault\">\n\
<meta property=\"og:description\" content=\"Your notes as plain Markdown in a folder you own. Links, graph, bases, canvas and maps, in a 10.5 MB app.\">\n\
<meta property=\"og:type\" content=\"website\">\n\
<meta property=\"og:url\" content=\"https://sandeep332005.github.io/rust-vault/\">\n\
<meta property=\"og:image\" content=\"https://sandeep332005.github.io/rust-vault/img/social-card.png\">\n\
<meta property=\"og:image:width\" content=\"1280\">\n\
<meta property=\"og:image:height\" content=\"640\">\n\
<meta name=\"twitter:card\" content=\"summary_large_image\">\n\
<meta name=\"twitter:image\" content=\"https://sandeep332005.github.io/rust-vault/img/social-card.png\">\n\
<meta name=\"theme-color\" content=\"#131314\">\n\
<link rel=\"icon\" href=\"logo.svg\" type=\"image/svg+xml\">\n\
<style>\n{SITE_CSS}\n</style></head><body>\n\
<nav><div class=\"wrap\"><a class=\"brand\" href=\"#\"><span data-logo></span>Rust Vault</a>\
<div class=\"links\"><a href=\"#size\">Size</a><a href=\"#features\">Features</a><a href=\"#cli\">CLI</a><a href=\"#download\">Download</a><a href=\"https://github.com/Sandeep332005/rust-vault\">GitHub</a></div>\
<a class=\"btn btn-primary btn-sm\" href=\"#download\">Get Rust Vault</a></div></nav>\n\
<header class=\"hero\"><div class=\"wrap\"><div class=\"logo\" data-logo></div>\
<h1>Think in links.<br><em>Keep every file.</em></h1>\
<p class=\"lead\">Rust Vault turns a folder of plain Markdown into a fast, connected workspace: links, a graph of everything, bases, canvas and maps. No account. No lock-in. Eleven megabytes.</p>\
<div class=\"cta\"><a class=\"btn btn-primary\" href=\"https://github.com/Sandeep332005/rust-vault/releases/latest\">{apple_btn}Download for Mac</a>\
<a class=\"btn btn-ghost\" href=\"https://github.com/Sandeep332005/rust-vault\">{gh_btn}Star on GitHub</a></div>\
<div class=\"cta-note\">macOS 12+ · Apple silicon · 5.9 MB download · MIT licensed · {done}/{total} Obsidian core plugins</div>\
<div class=\"shot reveal\"><div class=\"bar\"><i></i><i></i><i></i></div>\
<picture><source media=\"(prefers-color-scheme: light)\" srcset=\"img/workspace-light.jpg\"><img src=\"img/workspace-dark.jpg\" alt=\"The Rust Vault workspace: a note, its links highlighted in the graph, and backlinks\"></picture></div>\
</div></header>\n\
<section class=\"size\" id=\"size\"><div class=\"wrap\"><div class=\"size-grid\">\
<div class=\"reveal\"><p class=\"eyebrow\">Size on disk</p><div class=\"big\">50×</div><div class=\"big-sub\">smaller on disk than Obsidian</div>\
<h2>Everything you need.<br><em>Nothing you don't.</em></h2>\
<p class=\"sub\">A whole Electron browser ships inside most note apps. Rust Vault's engine is one native binary, and the Mac app wraps it in the WebKit your Mac already has.</p></div>\
<div class=\"reveal\"><div class=\"bars\" id=\"bars\">\
<div class=\"bar-row\"><div class=\"lbl\"><b>Rust Vault 0.1 for Mac</b><span>10.5 MB</span></div><div class=\"track\"><div class=\"fill rv\" style=\"--w:2%\"></div></div></div>\
<div class=\"bar-row\"><div class=\"lbl\"><b>Obsidian 1.15.1 for Mac</b><span>526 MB</span></div><div class=\"track\"><div class=\"fill ob\" style=\"--w:100%\"></div><span class=\"tag\">Electron + Chromium + Node.js</span></div></div>\
<p class=\"foot\">Installed app size measured with <code>du</code> on the same Mac (Apple silicon), December 2026. Obsidian is a trademark of its owners; Rust Vault is an independent project, not affiliated with it.</p></div>\
<div class=\"stats\"><div class=\"stat\"><b>5.9 MB</b><span>Mac download (.dmg)</span></div><div class=\"stat\"><b>1</b><span>binary: engine, server and CLI</span></div><div class=\"stat\"><b>0</b><span>accounts or cloud services</span></div></div></div>\
</div></div></section>\n\
{features_html}\
<section class=\"feature\"><div class=\"wrap\"><div class=\"reveal\" style=\"text-align:center;max-width:720px;margin:0 auto\"><p class=\"eyebrow\">In the box</p><h2>A complete workspace, <em>not a demo.</em></h2></div><div class=\"cards\">{cards_html}</div></div></section>\n\
<section class=\"feature flip\" id=\"cli\"><div class=\"wrap\"><div class=\"grid\">\
<div class=\"text reveal\"><p class=\"eyebrow\">For the terminal</p><h2>The same engine, <em>scriptable.</em></h2>\
<p>Everything the app knows about your vault, the CLI knows too: commands for stats, links, search, renames, publishing, coverage, and sync.</p>\
<ul><li>Find orphans and dead ends</li><li>Rename a note and rewrite every link</li><li>Publish a static site with sitemap and 404 page</li></ul></div>\
<div class=\"term reveal\"><span class=\"c\"># how connected is my vault?</span><br><span class=\"p\">$</span> rust-vault --vault ~/Notes stats<br><span class=\"c\"># who links here?</span><br><span class=\"p\">$</span> rust-vault --vault ~/Notes backlinks Ideas.md<br><span class=\"c\"># rename, and fix every link</span><br><span class=\"p\">$</span> rust-vault --vault ~/Notes rename Old.md New.md<br><span class=\"c\"># a website from your notes</span><br><span class=\"p\">$</span> rust-vault --vault ~/Notes publish<br><span class=\"c\"># snapshot, pull, push</span><br><span class=\"p\">$</span> rust-vault --vault ~/Notes sync full</div>\
</div></div></section>\n\
<section class=\"download\" id=\"download\"><div class=\"wrap\"><p class=\"eyebrow\">Download</p><h2>Free, open source, <em>yours.</em></h2><p class=\"sub\" style=\"margin:0 auto\">MIT licensed. Pick your platform, point it at a folder, start writing.</p><div class=\"platforms\">{platforms_html}</div>\
<p class=\"cta-note\" style=\"margin-top:26px\">First launch on macOS: right-click the app and choose Open (it is signed ad hoc, not notarized).<br>On Android, allow installing from your browser or files app when asked; your notes live in Android/data/io.github.sandeep332005.rustvault/files/Vault.<br>On Windows double-click Rust Vault.cmd; on Linux run rust-vault-app.sh. It opens in your browser, with notes in Documents/Rust Vault.</p></div></section>\n\
<footer><div class=\"wrap\"><a class=\"brand\" href=\"#\"><span data-logo></span>Rust Vault</a><span>Your notes, your folder, your rules.</span><span class=\"sp\"></span>\
<a href=\"https://github.com/Sandeep332005/rust-vault\">GitHub</a><a href=\"https://discord.gg/bFVsPfkTH9\">Discord</a><a href=\"https://github.com/Sandeep332005/rust-vault/discussions\">Discussions</a><a href=\"https://github.com/Sandeep332005/rust-vault/blob/main/LICENSE\">MIT License</a></div></footer>\n\
<script>fetch('logo.svg').then(r=>r.text()).then(svg=>document.querySelectorAll('[data-logo]').forEach(el=>{{el.innerHTML=svg;const s=el.querySelector('svg');if(s){{s.removeAttribute('class');s.style.width='100%';s.style.height='100%'}}if(!el.classList.contains('logo')){{el.style.display='inline-flex';el.style.width=el.closest('footer')?'24px':'30px';el.style.height=el.style.width}}}}));const io=new IntersectionObserver(es=>es.forEach(e=>{{if(e.isIntersecting){{e.target.classList.add('in');if(e.target.querySelector('#bars'))document.getElementById('bars').classList.add('in');io.unobserve(e.target)}}}}),{{threshold:.15}});document.querySelectorAll('.reveal').forEach(el=>io.observe(el));</script>\n\
</body></html>\n"
    )
}

pub fn build_site(out_html: &Path) -> crate::error::Result<()> {
    if let Some(parent) = out_html.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out_html, render_site_html())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_renders_toc_tables_and_logo_placeholder() {
        let md = "# Getting started {#start}\n\nIntro line.\n\n## Keys {#keys}\n\n| Key | Action |\n| --- | --- |\n| `a` | Do |\n";
        let html = render_help_html(md);
        assert!(html.contains("__LOGO__"));
        assert!(html.contains("<a href=\"#start\">Getting started</a>"));
        assert!(html.contains("<a href=\"#keys\">Keys</a>"));
        assert!(html.contains("<h1 id=\"start\">Getting started</h1>"));
        assert!(html.contains("<p class=\"lead\">Intro line.</p>"));
        assert!(html.contains("<table>"));
        assert!(html.contains("<code>a</code>"));
    }

    #[test]
    fn site_renders_live_coverage_counts_and_sections() {
        let html = render_site_html();
        assert!(html.contains("30/30 Obsidian core plugins"));
        assert!(html.contains("id=\"size\""));
        assert!(html.contains("id=\"features\""));
        assert!(html.contains("id=\"cli\""));
        assert!(html.contains("id=\"download\""));
        assert!(html.contains("img/workspace-dark.jpg"));
    }
}
