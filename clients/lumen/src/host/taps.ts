// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Which questions have only one sensible answer. Reads definitions and labels, without the engine.

/** The first part of a definition with this id. */
export function partOf(value: unknown, id: string): unknown {
  if (!value || typeof value !== "object") return null;
  const own = value as { id?: unknown; abilityId?: unknown };
  if (!Array.isArray(value) && (own.id === id || own.abilityId === id)) return value;
  for (const v of Object.values(value)) {
    const found = partOf(v, id);
    if (found) return found;
  }
  return null;
}
/** Everything an effect does is to add mana. Damage, a limit on its use or a counter is a price of its own. */
function onlyMana(effect: unknown): boolean {
  return Array.isArray(effect) && effect.length > 0 && effect.every((step) => {
    if (step?.op === "NATIVE_EFFECT") return step.id === "native.mana.add" && !step.params?.spellBenefit;
    return step?.op === "CHOOSE_MODE" && Array.isArray(step.modes) && step.modes.every((m: { effect?: unknown }) => onlyMana(m?.effect));
  });
}
/** An ability that costs nothing but the tap, by the id that the engine offers it under. */
export function freeTap(definition: unknown, offered: string): boolean {
  if (offered.startsWith("intrinsic:")) return true;
  // One ability with several results is offered once for each: "a1.mana.r".
  const a = (partOf(definition, offered) ?? partOf(definition, offered.replace(/\.mana\.[a-z]+$/, ""))) as { cost?: { cost?: string }[]; effect?: unknown } | null;
  return !!a && Array.isArray(a.cost) && a.cost.length === 1 && a.cost[0]?.cost === "TAP_SOURCE" && onlyMana(a.effect);
}
/** Parts of one sentence about how a card enters. They don't meddle with each other, so their order decides nothing. */
export function sameEntry(event: string, labels: readonly string[]): boolean {
  const of = labels.map((l) => /^\d+:f\d+a\d+(?=\.|$)/.exec(l)?.[0]);
  return event === "ZONE_CHANGE" && of.every((o) => o && o === of[0]);
}
/** Which choice of triggers has only one outcome: the same ability of copies of one card, about nothing else. */
export function sameTriggers(labels: readonly string[], card: (id: string) => string | undefined): boolean {
  const read = labels.map((l) => /^object (\d+) ability (\S+)$/.exec(l));
  const of = read.map((m) => m && card("OBJ_" + m[1]));
  return of.every((c, i) => c && c === of[0] && read[i]![2] === read[0]![2]);
}
