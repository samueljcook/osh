//! Browser controls for the development event stream.

pub(super) fn script(events_url: &str) -> String {
	const SCRIPT: &str = r##"<script>(() => {
	const events = new EventSource(EVENTS_URL);
	let overlay;
	let pendingCritical;
	function show(message, error) {
		if (!overlay) {
			overlay = document.createElement("div");
			overlay.id = "vorma-rebuilding-overlay";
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
		const current = document.getElementById("vorma-critical-css");
		const next = document.createElement("link");
		pendingCritical = next;
		next.rel = "stylesheet";
		next.href = "/.vorma/critical.css?" + Date.now();
		next.onload = () => {
			if (pendingCritical !== next) return;
			current?.remove();
			next.id = "vorma-critical-css";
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
		let swapped = false;
		for (const [oldHref, newHref] of pairs) {
			for (const link of document.querySelectorAll('link[rel="stylesheet"]')) {
				if (link.getAttribute("href") !== oldHref) continue;
				const next = link.cloneNode();
				next.setAttribute("href", newHref);
				if (next.hasAttribute("data-vorma-css-bundle")) {
					next.setAttribute("data-vorma-css-bundle", newHref);
				}
				next.onload = () => link.remove();
				next.onerror = () => {
					next.remove();
					show("Stylesheet update failed.", true);
				};
				link.after(next);
				swapped = true;
			}
		}
		if (swapped) clear();
		else window.location.reload();
	}
	events.onmessage = event => {
		let msg;
		try { msg = JSON.parse(event.data); } catch { return; }
		switch (msg.kind) {
			case "rebuilding": show("Rebuilding…", false); break;
			case "error":
				console.error("[vorma dev] Build error:", msg.msg);
				show("Build error. See the console for details.", true);
				break;
			case "ready": clear(); break;
			case "css": swapCritical(); break;
			case "css-links": swapLinks(msg.replacements); break;
			case "revalidate":
				clear();
				window.__vorma_dev?.revalidateFn();
				break;
			case "reload": window.location.reload(); break;
		}
	};
})();</script>"##;
	SCRIPT.replace(
		"EVENTS_URL",
		&serde_json::to_string(events_url).expect("loopback URL serializes"),
	)
}
