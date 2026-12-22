// Generated from ui/help.ts by npm run build.
// Built-in help (/help): instant search against /api/help/search,
// "/" and Ctrl-K focus, and match highlighting when arriving from
// a search result (?q=...). Everything is same-origin; the manual
// and its search index live in the binary, so this works offline
// on the LAN.
"use strict";
function helpQueryTerms(query) {
    return String(query || "")
        .toLowerCase()
        .split(/[^\p{L}\p{N}]+/u)
        .filter(Boolean);
}
// Wrap case-insensitive occurrences of terms in <mark> inside a
// root element's text nodes. Pure DOM work; exported for tests via
// the sandbox like app.js helpers.
function highlightTerms(root, terms, doc) {
    if (!root || !terms.length)
        return 0;
    const create = (tag) => (doc || document).createElement(tag);
    let count = 0;
    const walker = [];
    (function collect(node) {
        for (const child of node.childNodes || []) {
            if (child.nodeType === 3)
                walker.push(child);
            else if (child.nodeType === 1 && !["SCRIPT", "STYLE", "MARK"].includes(child.tagName)) {
                collect(child);
            }
        }
    })(root);
    for (const node of walker) {
        const text = node.nodeValue;
        const lower = text.toLowerCase();
        const segments = []; // [isMark, text]
        let i = 0;
        let plainFrom = 0;
        while (i < text.length) {
            let best = null;
            for (const term of terms) {
                if (lower.startsWith(term, i) && (!best || term.length > best.length))
                    best = term;
            }
            if (best) {
                if (i > plainFrom)
                    segments.push([false, text.slice(plainFrom, i)]);
                segments.push([true, text.slice(i, i + best.length)]);
                count++;
                i += best.length;
                plainFrom = i;
            }
            else {
                i++;
            }
        }
        if (!segments.length)
            continue;
        if (plainFrom < text.length)
            segments.push([false, text.slice(plainFrom)]);
        const frag = (doc || document).createDocumentFragment();
        for (const [isMark, seg] of segments) {
            if (isMark) {
                const mark = create("mark");
                mark.textContent = seg;
                frag.appendChild(mark);
            }
            else {
                frag.appendChild((doc || document).createTextNode(seg));
            }
        }
        node.parentNode.replaceChild(frag, node);
    }
    return count;
}
(function () {
    if (typeof document === "undefined" || !document.getElementById)
        return;
    const input = document.getElementById("help-search-input");
    const results = document.getElementById("help-search-results");
    if (!input || !results)
        return;
    // Highlight matches when arriving from search.
    const q = new URLSearchParams(location.search).get("q");
    if (q) {
        input.value = q;
        const article = document.querySelector("article.help");
        if (article)
            highlightTerms(article, helpQueryTerms(q));
    }
    // "/" or Ctrl/Cmd-K focuses search (unless already typing).
    document.addEventListener("keydown", (ev) => {
        const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName || "");
        if ((ev.key === "/" && !typing) || ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "k")) {
            ev.preventDefault();
            input.focus();
            input.select();
        }
        if (ev.key === "Escape" && document.activeElement === input) {
            results.replaceChildren();
        }
    });
    let timer = null;
    let seq = 0;
    input.addEventListener("input", () => {
        clearTimeout(timer);
        const query = input.value.trim();
        if (query.length < 2) {
            results.replaceChildren();
            return;
        }
        timer = setTimeout(async () => {
            const mine = ++seq;
            try {
                const res = await fetch("/api/help/search?q=" + encodeURIComponent(query));
                if (!res.ok)
                    return;
                const hits = await res.json();
                if (mine !== seq)
                    return; // a newer query superseded us
                results.replaceChildren();
                if (!hits.length) {
                    const p = document.createElement("p");
                    p.className = "muted";
                    p.textContent = "No matches in the manual for “" + query + "”.";
                    results.appendChild(p);
                    return;
                }
                for (const hit of hits.slice(0, 12)) {
                    const a = document.createElement("a");
                    a.className = "help-result";
                    a.href = hit.url;
                    const where = document.createElement("span");
                    where.className = "where";
                    where.textContent = hit.chapter + " › " + hit.section;
                    const snippet = document.createElement("div");
                    snippet.className = "snippet";
                    // snippet_html is server-escaped with only <mark> added.
                    snippet.innerHTML = hit.snippet_html;
                    a.append(where, snippet);
                    results.appendChild(a);
                }
            }
            catch (_) {
                /* offline or server gone: the form submit still works */
            }
        }, 150);
    });
})();
