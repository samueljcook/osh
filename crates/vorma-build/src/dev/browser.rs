//! Browser controls for the development event stream.

use serde::Serialize;

use crate::contract::{
	CRITICAL_CSS_ELEMENT_ID, CSS_BUNDLE_ATTR, CSS_PRELOAD_ATTR, DEV_CRITICAL_CSS_PATH,
	DEV_CSS_LINKS_EVENT, DEV_EVENT_CSS, DEV_EVENT_CSS_LINKS, DEV_EVENT_ERROR, DEV_EVENT_READY,
	DEV_EVENT_REBUILDING, DEV_EVENT_RELOAD, DEV_EVENT_REVALIDATE, DEV_OVERLAY_ELEMENT_ID,
	DEV_REVALIDATE_EVENT,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DevEventKinds {
	rebuilding: &'static str,
	error: &'static str,
	ready: &'static str,
	css: &'static str,
	css_links: &'static str,
	revalidate: &'static str,
	reload: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BrowserScriptConfig<'a> {
	events_url: &'a str,
	overlay_id: &'static str,
	critical_css_id: &'static str,
	critical_css_query_prefix: String,
	css_bundle_attr: &'static str,
	css_preload_attr: &'static str,
	revalidate_event: &'static str,
	css_links_event: &'static str,
	kinds: DevEventKinds,
}

pub(super) fn script(events_url: &str) -> String {
	const SCRIPT: &str = r##"<script>(() => {
	const CFG = __VORMA_DEV_CONFIG__;
	const events = new EventSource(CFG.eventsUrl);
	let overlay;
	let pendingCritical;
	let criticalSwapSeq = 0;
	function show(message, error) {
		if (!overlay) {
			overlay = document.createElement("div");
			overlay.id = CFG.overlayId;
			document.body.append(overlay);
		}
		overlay.textContent = message;
		overlay.setAttribute("role", error ? "alert" : "status");
	}
	function clear() {
		overlay?.remove();
		overlay = undefined;
	}
	function swapCritical() {
		pendingCritical?.remove();
		const current = document.getElementById(CFG.criticalCssId);
		const next = document.createElement("link");
		pendingCritical = next;
		next.rel = "stylesheet";
		next.href = CFG.criticalCssQueryPrefix + Date.now() + "-" + (++criticalSwapSeq);
		next.onload = () => {
			if (pendingCritical !== next) return;
			current?.remove();
			next.id = CFG.criticalCssId;
			pendingCritical = undefined;
			clear();
		};
		next.onerror = () => {
			if (pendingCritical !== next) return;
			next.remove();
			pendingCritical = undefined;
			show("Stylesheet update failed.", true);
		};
		if (current) current.after(next);
		else document.head.prepend(next);
	}
	function swapLinks(pairs) {
		if (!Array.isArray(pairs) || pairs.length === 0) {
			window.location.reload();
			return;
		}
		for (const [oldHref, newHref] of pairs) {
			for (const link of document.querySelectorAll('link[rel="stylesheet"]')) {
				if (link.hasAttribute(CFG.cssPreloadAttr)) continue;
				if (link.getAttribute("href") !== oldHref) continue;
				const next = link.cloneNode();
				next.setAttribute("href", newHref);
				if (next.hasAttribute(CFG.cssBundleAttr)) {
					next.setAttribute(CFG.cssBundleAttr, newHref);
				}
				next.onload = () => link.remove();
				next.onerror = () => {
					next.remove();
					show("Stylesheet update failed.", true);
				};
				link.after(next);
			}
		}
		clear();
		window.dispatchEvent(new Event(CFG.cssLinksEvent));
	}
	events.onmessage = event => {
		let msg;
		try { msg = JSON.parse(event.data); } catch { return; }
		switch (msg.kind) {
			case CFG.kinds.rebuilding: show("Rebuilding…", false); break;
			case CFG.kinds.error:
				console.error("[vorma dev] Build error:", msg.msg);
				show("Build error. See the console for details.", true);
				break;
			case CFG.kinds.ready: clear(); break;
			case CFG.kinds.css: swapCritical(); break;
			case CFG.kinds.cssLinks: swapLinks(msg.replacements); break;
			case CFG.kinds.revalidate:
				clear();
				window.dispatchEvent(new Event(CFG.revalidateEvent));
				break;
			case CFG.kinds.reload: window.location.reload(); break;
		}
	};
})();</script>"##;
	let config = BrowserScriptConfig {
		events_url,
		overlay_id: DEV_OVERLAY_ELEMENT_ID,
		critical_css_id: CRITICAL_CSS_ELEMENT_ID,
		critical_css_query_prefix: format!("{DEV_CRITICAL_CSS_PATH}?"),
		css_bundle_attr: CSS_BUNDLE_ATTR,
		css_preload_attr: CSS_PRELOAD_ATTR,
		revalidate_event: DEV_REVALIDATE_EVENT,
		css_links_event: DEV_CSS_LINKS_EVENT,
		kinds: DevEventKinds {
			rebuilding: DEV_EVENT_REBUILDING,
			error: DEV_EVENT_ERROR,
			ready: DEV_EVENT_READY,
			css: DEV_EVENT_CSS,
			css_links: DEV_EVENT_CSS_LINKS,
			revalidate: DEV_EVENT_REVALIDATE,
			reload: DEV_EVENT_RELOAD,
		},
	};
	let config_json = serde_json::to_string(&config).expect("dev browser config serializes");
	SCRIPT.replace("__VORMA_DEV_CONFIG__", &config_json)
}
