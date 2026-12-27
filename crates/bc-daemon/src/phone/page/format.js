// Numbers and times as the window writes them.

const whole = Math.floor;
const DAY = 86_400_000;

/** How long something that ended took: "3.2s", "59s", "5m 34s", "1h 12m". */
export function took(ms) {
	ms = Math.max(0, ms);
	return ms > 9_949 ? running(ms) : `${whole((ms + 50) / 1000)}.${whole((ms + 50) / 100) % 10}s`;
}

/** The same for something that still counts, so in whole seconds. */
export function running(ms) {
	const s = whole(Math.max(0, ms) / 1000);
	if (s < 60) return `${s}s`;
	if (s < 3600) return `${whole(s / 60)}m ${s % 60}s`;
	if (s < 86_400) return `${whole(s / 3600)}h ${whole(s / 60) % 60}m`;
	return `${whole(s / 86_400)}d ${whole(s / 3600) % 24}h`;
}

/** One unit, for lists: "now", "5m", "3h", "2d". */
export function age(ms) {
	const m = whole(Math.max(0, ms) / 60_000);
	if (m < 1) return "now";
	if (m < 60) return `${m}m`;
	return m < 1440 ? `${whole(m / 60)}h` : `${whole(m / 1440)}d`;
}

/** "14:32" today, "Mon 14:32" up to six days away, "24 Dec 14:32" beyond. */
export function clock(at, now) {
	if (!at) return "";
	const [a, b] = [new Date(at), new Date(now)];
	const midnight = (d) => Date.UTC(d.getFullYear(), d.getMonth(), d.getDate());
	const days = Math.abs(midnight(a) - midnight(b)) / DAY;
	const time = a.toTimeString().slice(0, 5);
	const say = (what) => a.toLocaleString("en", { [what]: "short" });
	if (days < 1) return time;
	return days < 7 ? `${say("weekday")} ${time}` : `${a.getDate()} ${say("month")} ${time}`;
}

/** "1,204" */
export const count = (n) => n.toLocaleString("en");

/** "1 file", "1,204 files" */
export const counted = (n, one) => `${count(n)} ${one}${n === 1 ? "" : "s"}`;

// Rust rounds a tie to the even digit.
const tenth = (n) => (n % 1 === 0.25 ? n - 0.05 : n).toFixed(1);

/** "840", "12k", "1.2M" */
export function tokens(n) {
	if (n < 1000) return String(n);
	return n < 999_500 ? `${whole((n + 500) / 1000)}k` : `${tenth(n / 1e6)}M`;
}

/** "840 bytes", "84 KB", "1.2 MB" */
export function bytes(n) {
	if (n < 1024) return counted(n, "byte");
	return n < 1_048_064 ? `${whole((n + 512) / 1024)} KB` : `${tenth(n / 1_048_576)} MB`;
}

export function callTime(at, end, now, active) {
	if (!at || end === 0) return null;
	if (active) return running(now - at);
	return end && end - at >= 1000 ? took(end - at) : null;
}
