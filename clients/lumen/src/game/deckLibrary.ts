// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardCatalog } from "@fineprint/wasm";
import type { Host } from "../host/client";
import type { DeckDraft, DeckEditor, DeckListing, FormatInfo } from "../ui/contract";
import { decksFor } from "./formats";
import { parseDeckList } from "./importList";
import { readPack, type Collection } from "./pack";

/** Keep local edits separate from the immutable pack, and from other databases. */
export async function deckLibrary(collection: Collection, formats: FormatInfo[], host: Host): Promise<DeckEditor> {
  const { database, pack } = collection;
  const fingerprint = collection.home ??= crypto.subtle
    ? Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", database as Uint8Array<ArrayBuffer>))).join(".")
    : undefined;
  const key = (id: string) => "lumen.decks.v1." + fingerprint + "." + id;
  const saved = pack.saved ??= new Map<string, DeckListing[]>();
  if (fingerprint) for (const { id } of formats) {
    const known = saved.get(id);
    if (known) {
      for (const d of known) d.unfinished = !(await host.valid(id, [d.deck])) || undefined;
      continue;
    }
    try {
      const raw = localStorage.getItem(key(id));
      if (!raw) continue;
      const input = JSON.parse(raw);
      const restored = readPack({ decks: input }).decks;
      const safe: DeckListing[] = [];
      for (const [i, listing] of restored.entries()) {
        const localId = input[i].localId;
        if (typeof localId !== "string" || safe.some((d) => d.localId === localId)) continue;
        // The engine may think otherwise than when the deck was saved.
        safe.push({ ...listing, localId, unfinished: !(await host.valid(id, [listing.deck])) || undefined });
      }
      saved.set(id, safe);
    } catch { /* Ignore inaccessible storage and malformed drafts. */ }
  }

  function write(format: string, next: DeckListing[]) {
    if (next.length > 100) throw new Error("Delete a saved deck first. Each format holds up to 100.");
    if (!fingerprint) throw new Error("Open Lumen on localhost or HTTPS to save decks on this device.");
    try {
      if (next.length) localStorage.setItem(key(format), JSON.stringify(next));
      else localStorage.removeItem(key(format));
    } catch {
      throw new Error("Allow local storage or free some space, then save again.");
    }
    saved.set(format, next);
  }
  const draftKey = "lumen.draft.v1." + fingerprint;
  let draft: DeckDraft | null = null, table: Promise<CardCatalog> | undefined;
  /** Read when it is first wanted: the deck builder may be open while an update gets ready. */
  function stored(): DeckDraft | null {
    if (fingerprint) try {
      const input = JSON.parse(localStorage.getItem(draftKey) ?? "null");
      if (input && formats.some((f) => f.id === input.format)) {
        const [{ name, cover, deck }] = readPack({ decks: [input] }).decks;
        const localId = saved.get(input.format)?.find((d) => d.localId === input.localId)?.localId;
        return { format: input.format, localId, name, cover, deck };
      }
    } catch { /* As above. */ }
    return null;
  }
  return {
    catalog: () => table ??= host.catalog().catch((error) => { table = undefined; throw error; }),
    draft: () => draft ??= stored(),
    keep(next) {
      draft = next;
      if (fingerprint) try {
        if (next) localStorage.setItem(draftKey, JSON.stringify(next));
        else localStorage.removeItem(draftKey);
      } catch { /* The draft still lasts as long as the page. */ }
    },
    check: (format, deck) => host.checkDeck(format, deck),
    parse: (text) => parseDeckList(text, pack),
    save(format, listing, previous) {
      const localId = previous ?? crypto.getRandomValues(new Uint32Array(4)).join("-");
      const entries = saved.get(format) ?? [];
      const item = { ...listing, localId };
      write(format, // A draft can outlive its deck.
        entries.some((e) => e.localId === localId) ? entries.map((e) => e.localId === localId ? item : e) : [...entries, item]);
      return decksFor(pack, format).decks.findIndex((d) => d.localId === localId);
    },
    remove(format, id) {
      write(format, (saved.get(format) ?? []).filter((d) => d.localId !== id));
    },
  };
}
