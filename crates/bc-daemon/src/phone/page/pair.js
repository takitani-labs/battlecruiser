// Trades a code for the right to come in. The code of a QR code is behind the `#`, so that it is never sent by itself.

const [form, field, why] = ["pair", "code", "why"].map((id) => document.getElementById(id));

const WRONG = {
	403: "This code is wrong. Type it again.",
	410: "This code no longer works. Ask for a new one in the window.",
};

async function pair() {
	why.textContent = "";
	try {
		const { ok, status } = await fetch("/pair", { method: "POST", body: field.value });
		if (ok) location.replace("/");
		else why.textContent = WRONG[status] ?? "That did not work. Try again.";
	} catch {
		why.textContent = "There is no connection to the computer. Is Tailscale on?";
	}
}

form.onsubmit = (event) => {
	event.preventDefault();
	pair();
};

// Whoever comes from another page, such as a camera app, is not known here yet: that visit does not show who it is.
const code = location.hash.slice(1);
history.replaceState(null, "", "/");
const known = await fetch("/").catch(() => null);
if (known?.ok) location.replace("/");
else if (code) {
	field.value = code;
	pair();
}
