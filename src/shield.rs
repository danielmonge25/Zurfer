// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Ad and tracker blocking with adblock-rust: network requests, element
//! hiding and uBlock Origin scriptlets. No platform code.

use std::collections::HashSet;

use adblock::Engine;
use adblock::request::Request;
use adblock::resources::Resource;

/// Filter lists and scriptlets, compiled and deflated by `build.rs`.
static FILTERS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/filters.dat.z"));
static SCRIPTLETS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/scriptlets.json.z"));

/// Runs in every page before its own scripts (top frame only). Defines
/// `__zurferHide(css)` and reports the page's class and id names to Zurfer,
/// which answers with CSS for the matching generic hiding rules.
pub const PAGE_SCRIPT: &str = r#"(()=>{if(window.top!==window)return;
const st=document.createElement('style');
const put=()=>{if(st.isConnected)return;const r=document.head||document.documentElement;if(r)r.appendChild(st);else setTimeout(put)};
Object.defineProperty(window,'__zurferHide',{value:c=>{st.textContent+=c;put()}});
const seen=new Set(),q=[];let t=0;
const add=e=>{if(e.id&&!seen.has('#'+e.id)){seen.add('#'+e.id);q.push('#'+e.id)}
for(const c of e.classList||[])if(!seen.has('.'+c)){seen.add('.'+c);q.push('.'+c)}};
const send=()=>{t=0;if(q.length&&window.ipc)window.ipc.postMessage('g '+q.splice(0).join(' '))};
const scan=n=>{add(n);if(n.querySelectorAll)for(const e of n.querySelectorAll('[id],[class]'))add(e);if(!t)t=setTimeout(send,30)};
new MutationObserver(ms=>{for(const m of ms){if(m.type==='attributes')scan(m.target);
else for(const n of m.addedNodes)if(n.nodeType===1)scan(n)}})
.observe(document,{childList:true,subtree:true,attributes:true,attributeFilter:['id','class']});})();"#;

/// The blocking engine, loaded once at startup.
pub struct Shield {
    engine: Engine,
}

/// Cosmetic filtering for one page.
pub struct Cosmetics {
    /// Script to run at document start: site-specific hiding + scriptlets.
    pub script: String,
    /// Class/id selectors exempt from generic hiding on this page.
    pub exceptions: HashSet<String>,
    /// True if generic hiding is disabled for this page.
    pub generichide: bool,
}

impl Shield {
    /// Loads the filters: `updated` (a newer compiled list from the weekly
    /// update) if given and valid, else the ones bundled in the binary.
    pub fn new(updated: Option<Vec<u8>>) -> Self {
        let inflate =
            |z| miniz_oxide::inflate::decompress_to_vec(z).expect("bundled data is valid");
        let mut engine = Engine::default();
        if !updated.is_some_and(|d| engine.deserialize(&d).is_ok()) {
            engine
                .deserialize(&inflate(FILTERS))
                .expect("bundled filters are valid");
        }
        let resources: Vec<Resource> =
            serde_json::from_slice(&inflate(SCRIPTLETS)).expect("bundled scriptlets are valid");
        engine.use_resources(resources);
        Self { engine }
    }

    /// Should this request be blocked? `kind` is an adblock request type
    /// such as "script", "image" or "xmlhttprequest"; `page` is the URL of
    /// the page making the request.
    pub fn blocks(&self, url: &str, page: &str, kind: &str, method: &str) -> bool {
        Request::new(url, page, kind, method)
            .is_ok_and(|r| self.engine.check_network_request(&r).should_block())
    }

    /// Site-specific hiding rules and scriptlets for `url`.
    pub fn cosmetics(&self, url: &str) -> Cosmetics {
        let r = self.engine.url_cosmetic_resources(url);
        // One rule per selector: an invalid selector then drops only itself.
        let css: String = r
            .hide_selectors
            .iter()
            .map(|s| format!("{s}{{display:none!important}}\n"))
            .collect();
        let script = format!(
            "if(window.top===window){{window.__zurferHide&&__zurferHide({});{}}}",
            js_string(&css),
            r.injected_script
        );
        Cosmetics {
            script,
            exceptions: r.exceptions,
            generichide: r.generichide,
        }
    }

    /// CSS hiding the generic-rule matches among `names` ("#id" / ".class"
    /// tokens separated by spaces, as sent by [`PAGE_SCRIPT`]).
    pub fn generic_css(&self, names: &str, exceptions: &HashSet<String>) -> String {
        let (mut classes, mut ids) = (Vec::new(), Vec::new());
        for n in names.split(' ') {
            if let Some(c) = n.strip_prefix('.') {
                classes.push(c);
            } else if let Some(i) = n.strip_prefix('#') {
                ids.push(i);
            }
        }
        self.engine
            .hidden_class_id_selectors(classes, ids, exceptions)
            .iter()
            .map(|s| format!("{s}{{display:none!important}}\n"))
            .collect()
    }
}

/// `s` as a JavaScript string literal, safe to embed in a script.
pub fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_ads_and_trackers_but_not_pages() {
        let s = Shield::new(None);
        let page = "https://example.com/";
        assert!(s.blocks(
            "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
            page,
            "script",
            "GET"
        ));
        assert!(s.blocks(
            "https://www.google-analytics.com/analytics.js",
            page,
            "script",
            "GET"
        ));
        assert!(s.blocks(
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            page,
            "script",
            "GET"
        ));
        assert!(!s.blocks("https://example.com/app.js", page, "script", "GET"));
        assert!(!s.blocks(
            "https://en.wikipedia.org/wiki/Rust",
            page,
            "document",
            "GET"
        ));
        // Pop-under networks, checked the way new windows are.
        assert!(s.blocks("https://popads.net/x", page, "subdocument", "GET"));
    }

    #[test]
    fn generic_hiding_matches_ad_classes() {
        let s = Shield::new(None);
        let css = s.generic_css(".ad-banner-300 .content #main", &HashSet::new());
        assert!(css.contains(".ad-banner-300"), "{css}");
        assert!(!css.contains(".content"));
    }

    #[test]
    fn scriptlets_are_injected() {
        let s = Shield::new(None);
        // EasyList / uBO carry site rules for YouTube's ads (json-prune etc.).
        let c = s.cosmetics("https://www.youtube.com/watch?v=x");
        assert!(c.script.contains("function"), "no scriptlets for YouTube");
    }

    #[test]
    fn js_strings_are_escaped() {
        let out = js_string(concat!("q", '"', "b", '\\', "n", '\n', "</style>"));
        let expected = concat!(
            '"',
            "q",
            '\\',
            '"',
            "b",
            '\\',
            '\\',
            "n",
            '\\',
            "n",
            '\\',
            "u003c/style>",
            '"'
        );
        assert_eq!(out, expected);
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "timing needs a release build")]
    fn checks_are_fast() {
        let s = Shield::new(None);
        let start = std::time::Instant::now();
        for i in 0..1000 {
            s.blocks(
                &format!("https://cdn{i}.example.net/x/{i}.js"),
                "https://news.example.com/",
                "script",
                "GET",
            );
        }
        let per = start.elapsed() / 1000;
        assert!(
            per < std::time::Duration::from_micros(500),
            "{per:?} per check"
        );
    }
}

#[cfg(test)]
mod load_time {
    #[test]
    #[cfg_attr(debug_assertions, ignore = "timing needs a release build")]
    fn loads_quickly() {
        let start = std::time::Instant::now();
        let _s = super::Shield::new(None);
        let took = start.elapsed();
        eprintln!("Shield::new took {took:?}");
        assert!(took < std::time::Duration::from_millis(300), "{took:?}");
    }
}
