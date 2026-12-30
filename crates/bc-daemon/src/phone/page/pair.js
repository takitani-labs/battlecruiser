// Trades a code for the right to come in. The code of a QR code is behind the `#`, so that it is never sent by itself.

const [form, field, why] = ["pair", "code", "why"].map((id) => document.getElementById(id));

async function pair() {
	why.textContent = "";
	try {
		const answer = await fetch("/pair", { method: "POST", body: field.value });
		const said = await answer.text();
		if (!answer.ok) return (why.textContent = said);
		// The cookie goes to every port of this address. This stays here.
		localStorage.setItem("secret", said);
		location.replace("/");
	} catch {
		why.textContent = "There is no connection to the computer. Is Tailscale on?";
	}
}

form.onsubmit = (event) => {
	event.preventDefault();
	pair();
};

// Whoever comes from another page, such as a camera app or Android Share, is not known here yet: that visit does not show who it is.
if (location.pathname === "/share" && location.search) sessionStorage.share = location.search;
const [code] = /\w{4}-\w{4}$/.exec(location.hash) ?? [];
history.replaceState(null, "", "/");
const known = localStorage.getItem("secret") && (await fetch("/").catch(() => null));
if (known?.ok) location.replace("/");
else if (code) {
	field.value = code;
	pair();
}
