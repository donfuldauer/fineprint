// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The last imported collection, kept in this browser as one record. What comes back is checked like a picked file.
const NAME = "fineprint.lumen.collection", STORE = "last", KEY = 0;
/** Some browsers never answer when storage is blocked. */
const PATIENCE = 5000;

export interface Kept {
  label: string;
  database: Uint8Array;
  /** Text of the deck file. */
  decks: string;
  /** The engine's receipt for this database. It never comes from a picked file. */
  receipt: string | null;
  /** Names the saved decks when the cards were updated since. */
  home?: string;
}

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    let late = false;
    const timer = setTimeout(() => {
      late = true;
      reject(new Error("Storage did not answer."));
    }, PATIENCE);
    const request = indexedDB.open(NAME, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    request.onerror = () => {
      clearTimeout(timer);
      reject(request.error);
    };
    request.onsuccess = () => {
      clearTimeout(timer);
      if (late) request.result.close();
      else resolve(request.result);
    };
  });
}
async function run<T>(db: IDBDatabase, mode: IDBTransactionMode, act: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  try {
    return await new Promise((resolve, reject) => {
      const work = db.transaction(STORE, mode), request = act(work.objectStore(STORE));
      work.oncomplete = () => resolve(request.result);
      work.onerror = work.onabort = () => reject(work.error ?? request.error);
    });
  } finally {
    db.close();
  }
}

/** The stored collection. Null when there is none or storage is blocked. Rejects when it is damaged. */
export async function recall(): Promise<Kept | null> {
  let db: IDBDatabase;
  try {
    db = await open();
  } catch {
    return null;
  }
  const found = await run<unknown>(db, "readonly", (store) => store.get(KEY));
  if (found === undefined) return null;
  const { label, database, decks, receipt, home } = (found ?? {}) as Partial<Kept>;
  if (typeof label !== "string" || !(database instanceof Uint8Array) || typeof decks !== "string") throw new Error("The stored cards are damaged.");
  return { label, database, decks, receipt: typeof receipt === "string" ? receipt : null, ...(typeof home === "string" ? { home } : {}) };
}
/** Whether these are the bytes that the database was made of. True where the browser can't tell. */
export async function intact(database: Uint8Array): Promise<boolean> {
  if (!crypto.subtle) return true;
  const [digest, start] = [database.subarray(5, 37), 41];
  const found = new Uint8Array(await crypto.subtle.digest("SHA-256", database.subarray(start) as Uint8Array<ArrayBuffer>));
  return digest.length === found.length && found.every((b, i) => b === digest[i]);
}
/** Replaces the stored collection. When this fails the earlier one stays. */
export async function remember(kept: Kept): Promise<void> {
  await run(await open(), "readwrite", (store) => store.put(kept, KEY));
}
/** Without storage there is nothing to forget. */
export async function forget(): Promise<void> {
  const db = await open().catch(() => null);
  if (db) await run<undefined>(db, "readwrite", (store) => store.delete(KEY));
}
