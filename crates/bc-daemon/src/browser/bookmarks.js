(function () {
    const href = location.href || "";
    if (/\/i\/flow\/login|\/login(\?|$|\/)/i.test(href)) {
        return { state: "login", href, items: [] };
    }
    const articles = Array.from(document.querySelectorAll('article[data-testid="tweet"]'));
    if (articles.length === 0) {
        if (
            document.querySelector(
                '[data-testid="emptyState"], [data-testid="empty_state_header_text"], [data-testid="empty_state_body_text"]'
            )
        ) {
            return { state: "empty", href, items: [] };
        }
        const hasAccount = !!document.querySelector('[data-testid="SideNav_AccountSwitcher_Button"]');
        const hasLogin = !!document.querySelector('[data-testid="loginButton"], a[href="/login"]');
        if (document.readyState === "complete" && !hasAccount && hasLogin) {
            return { state: "login", href, items: [] };
        }
        return { state: "loading", href, items: [] };
    }
    const items = [];
    for (const article of articles) {
        let url = "";
        let createdAt = null;
        const times = article.querySelectorAll("time[datetime]");
        for (const time of times) {
            const link = time.closest('a[href*="/status/"]');
            if (link) {
                const raw = link.getAttribute("href") || "";
                const match = raw.match(/^\/([^/]+)\/status\/(\d+)/);
                if (match) {
                    url = "https://x.com/" + match[1] + "/status/" + match[2];
                    const parsed = Date.parse(time.getAttribute("datetime") || "");
                    if (!Number.isNaN(parsed)) createdAt = parsed;
                    break;
                }
            }
        }
        if (!url) continue;

        let author = "";
        const userEl = article.querySelector('[data-testid="User-Name"]');
        if (userEl) {
            const parts = (userEl.innerText || "")
                .split("\n")
                .map((s) => s.trim())
                .filter(Boolean);
            const handle = parts.find((p) => p.startsWith("@")) || "";
            const name = parts.find((p) => !p.startsWith("@") && p !== "·") || "";
            author = name && handle ? name + " (" + handle + ")" : handle || name;
        }

        const textNodes = Array.from(article.querySelectorAll('[data-testid="tweetText"]'));
        let body = "";
        if (textNodes.length > 0) {
            body = (textNodes[0].innerText || "").trim();
            if (textNodes.length > 1) {
                const quote = (textNodes[1].innerText || "").trim();
                if (quote) body = body ? body + "\n\n> " + quote : quote;
            }
        }

        const expanded = [];
        let hasTco = false;
        const anchors = Array.from(article.querySelectorAll("a[href]"));
        for (const a of anchors) {
            const rawHref = a.href || "";
            if (!rawHref || rawHref.startsWith("https://x.com/") || rawHref.startsWith("https://twitter.com/")) {
                continue;
            }
            if (rawHref.startsWith("https://t.co/") || rawHref.startsWith("http://t.co/")) {
                hasTco = true;
                const shown = (a.innerText || "").trim();
                if (shown && /^https?:\/\//i.test(shown)) {
                    const clean = shown.replace(/…$/, "");
                    if (!expanded.includes(clean)) expanded.push(clean);
                }
            } else if (/^https?:\/\//i.test(rawHref)) {
                if (!expanded.includes(rawHref)) expanded.push(rawHref);
            }
        }
        const truncated = !!article.querySelector('[data-testid="tweet-text-show-more-link"]');
        const firstLine = body.split("\n").map((l) => l.trim()).find(Boolean) || "";
        const handleMatch = author.match(/@[A-Za-z0-9_]+/);
        const handle = handleMatch ? handleMatch[0] : author;
        const title = handle && firstLine
            ? handle + ": " + (firstLine.length > 100 ? firstLine.slice(0, 100) + "…" : firstLine)
            : firstLine.slice(0, 100) || author;

        items.push({
            url,
            title,
            author,
            body,
            expanded_urls: expanded,
            created_at: createdAt,
            needs_enrich: truncated || hasTco || !body,
        });
    }
    const maxY = Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0);
    return { state: "ready", items, scrollY: window.scrollY, maxY };
})()
