// What the host sends to a friend, in the lobby: the address of this page, if it is one that a friend can open.

import { S } from "../strings";
import { el } from "./dom";

/** How to start the server and get an address that works from outside. */
export const GUIDE_TO_FRIENDS = "https://github.com/DiPoon/sand-table/blob/main/docs/play-with-friends.md";

/** The address for a friend, or null where this page was opened with one that only works on this computer. */
export function addressFor({ hostname, href }: Pick<Location, "hostname" | "href">): string | null {
  if (hostname === "localhost" || hostname.endsWith(".localhost") || hostname === "[::1]" || hostname === "0.0.0.0" || /^127\./.test(hostname)) return null;
  const url = new URL(href);
  const match = url.searchParams.get("match"); // the rest is about this browser only
  url.search = url.hash = "";
  if (match) url.searchParams.set("match", match);
  return url.href;
}

export function invite(parent: HTMLElement): HTMLElement {
  const root = el("div", "invite", parent);
  const address = addressFor(location);
  if (!address) {
    const text = el("p", "", root, S.invite.local(location.host));
    const how = el("a", "", text, S.invite.how);
    how.href = `${GUIDE_TO_FRIENDS}#2-주소를-낸다`;
    how.target = "_blank";
    how.rel = "noopener";
    return root;
  }
  const label = el("label", "field", root);
  el("span", "", label, S.invite.title);
  const row = el("div", "invite-row", label);
  const field = el("input", "", row);
  field.readOnly = true;
  field.value = address;
  field.addEventListener("focus", () => field.select());
  const copy = el("button", "", row, S.invite.copy);
  copy.type = "button";
  let timer = 0;
  copy.addEventListener("click", async () => {
    let copied = true;
    try {
      await navigator.clipboard.writeText(address);
    } catch {
      // Not there on a page without https, and it may be refused.
      field.select();
      copied = document.execCommand("copy");
    }
    copy.textContent = copied ? S.invite.copied : S.invite.copy;
    clearTimeout(timer);
    timer = window.setTimeout(() => (copy.textContent = S.invite.copy), 2000);
  });
  return root;
}
