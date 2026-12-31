// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Plain words for what the engine reports in codes.
import type { Verdict } from "../host/protocol";

const TIMING: Record<string, string> = {
  SORCERY_TIMING: "Only on your turn while nothing is waiting to resolve.",
  OWN_TURN_STACK_EMPTY: "Only on your turn while nothing is waiting to resolve.",
  OWN_TURN: "Only on your turn.",
  OPPONENT_TURN: "Only on an opponent's turn.",
  COMBAT: "Only during combat.",
};
const REASON: Record<string, string> = {
  PROHIBITED: "An effect doesn't allow this.",
  LAND_PLAYS_EXHAUSTED: "You have already played your lands this turn.",
  FACE_UP: "This card can't be turned face up now.",
  NO_SUCH_ACTION: "That isn't possible with this card now.",
  NO_PERMISSION: "Nothing lets you play this from there.",
  IS_LAND: "Lands are played, not cast.",
  LIMIT_REACHED: "This has been used as often as it can be.",
  SUMMONING_SICK: "This creature has to wait a turn.",
  CONDITION_NOT_MET: "Its condition isn't met.",
};
/** Why the engine refuses an answer, in one line. Empty when it does not. */
export function verdictText(v: Verdict): string {
  if (v.legal) return "";
  const said = v.failures.map((f) => f.kind === "TIMING" ? TIMING[String(f.required)] ?? "Not at this time."
    : REASON[f.kind] ?? "This isn't available now.");
  if (!said.length && v.invalidChoice) said.push("That choice isn't allowed.");
  if (v.redacted) said.push("Something hidden also affects this.");
  return [...new Set(said)].join(" ");
}

const COST: Record<string, string> = {
  TAP_SOURCE: "{T}", UNTAP_SOURCE: "untap this", unpayable: "a cost that can't be paid", DISCARD: "discard", SACRIFICE: "sacrifice",
};
/** A cost as the player reads it: symbols stay, engine words become plain ones. */
export const costText = (cost: string) => cost.replace(/\bunpayable\b|\b[A-Z]{2,}(_[A-Z]+)*\b/g,
  (w) => COST[w] ?? w.toLowerCase().replace(/_/g, " "));

/** How a card is cast, when not for its usual cost. Empty for the usual way. */
const WAY: Record<string, string> = {
  NORMAL: "", ALTERNATIVE: "For another cost", WITHOUT_PAYING: "Without paying its mana cost", CASCADE: "Without paying its mana cost",
  DISCOVER: "Without paying its mana cost", SEARCH: "Without paying its mana cost", ADVENTURE: "As an adventure", OMEN: "As an omen",
  WARPED: "From exile", PLOT: "Plotted, without paying its mana cost", MORPH: "Face down", DISGUISE: "Face down",
};
export const castWay = (mode: string): string | undefined => WAY[mode.toUpperCase()];

/** What a choice of cards is for, by the rule behind it. `n` is a count such as "2 cards". */
export function purpose(rule: string, n: string, about: string, one: boolean): { title: string; note: string } | null {
  const N = n.replace(/^choose /i, "");
  switch (/\d{3}\.\d+[a-z]*/.exec(rule)?.[0]) {
    case "704.5j": return { title: "Choose which one to keep", note: "The others go to the graveyard." };
    case "401.4": return { title: "Put on the bottom?", note: `${one ? "If you choose it, it goes" : "Cards you choose go"} to the bottom of the library. ${one ? "Otherwise it stays" : "The rest stay"} on top.` };
    case "514.1": return { title: "Discard " + N, note: "Your turn ends with at most as many cards as your hand can hold." };
    case "701.23a": return { title: "Search the library", note: "Choose " + N + "." };
    case "701.9b": return { title: "Choose " + N + " to discard", note: "" };
    case "701.21a": return { title: "Choose " + N + " to sacrifice", note: "" };
    case "601.2h": return { title: "Choose " + N + " to pay the cost", note: "" };
    default:
      return /\bsurveil\b/i.test(about) ? { title: "Put into the graveyard?", note: `${one ? "If you choose it, it goes" : "Cards you choose go"} to the graveyard. ${one ? "Otherwise it stays" : "The rest stay"} on top of the library.` } : null;
  }
}

const HAPPENING: Record<string, string> = {
  ZONE_CHANGE: "A card would move to another zone.", DRAW: "A card would be drawn.", DAMAGE: "Damage would be dealt.",
  LIFE_CHANGE: "A life total would change.", ADD_COUNTERS: "Counters would be added.", REMOVE_COUNTERS: "Counters would be removed.",
  TAP: "Something would become tapped.", UNTAP: "Something would untap.", CREATE_TOKEN: "A token would be created.",
  TURN_BEGINS: "A turn would begin.", PHASE_BEGINS: "A phase would begin.", STEP_BEGINS: "A step would begin.",
  ATTACH: "Something would become attached.", UNATTACH: "Something would become unattached.", BECOME_COPY: "Something would become a copy.",
  TURN_FACE_UP: "A card would be turned face up.", TURN_FACE_DOWN: "A card would be turned face down.",
};
/** The event a replacement effect would change. */
export const happening = (event: string) => HAPPENING[event] ?? "Something is about to happen.";

const ISSUE: Record<string, string> = {
  INVALID_LEADER: "Leader", COLOR_IDENTITY: "Color identity", INVALID_FORMAT_CONFIG: "Rules preset", INVALID_COUNT: "Number of copies",
  MAIN_TOO_SMALL: "Smallest main deck", MAIN_TOO_LARGE: "Largest main deck", SIDEBOARD_TOO_LARGE: "Largest sideboard",
  TOO_MANY_COPIES: "Copies per card", BANNED: "Ban list", NOT_LEGAL: "Allowed in this format", BAN_LIST_UNAVAILABLE: "Ban list",
  DIGITAL_ONLY_CARD: "Digital-only card", UNKNOWN_CARD: "Card not in the card database", UNSUPPORTED_CARD: "Rules support",
  PARTIAL_CARD: "Rules support", BELOW_MIN_SUPPORT: "Rules support",
};
/** The deck rule behind a finding. */
export const issueRule = (code: string) => ISSUE[code] ?? "Deck rule";

const span = (r: Record<string, unknown>) => (Array.isArray(r.tokens) ? r.tokens : [])
  .map((t: { text?: unknown; value?: unknown; name?: unknown }) => String(t?.text ?? t?.value ?? t?.name ?? "")).filter(Boolean).join(" ");
const LONGEST_GAP = 1000;
/** What the engine cannot do yet for a card, one line each. */
export function gapLines(gap: { status: string; knownGaps: string[]; residue: Record<string, unknown>[]; faults: string[] }): string[] {
  const lines = [gap.status === "PARTIAL" ? "Some of this card does not work yet." : "This card does not work yet."];
  // A gap that starts with the place of its ability repeats the printed line below, in the engine's wording.
  const printed = gap.residue.some((r) => typeof r.text === "string" && r.text);
  for (const g of gap.knownGaps) {
    const line = g.replace(/^f\d+a\d+: /, "");
    // This ability was read, so no printed line below tells of it.
    if (line === "unsupported operations") lines.push("One ability needs something that the engine cannot do yet.");
    else if (line === g || !printed) lines.push("Known gap: " + line);
  }
  for (const r of gap.residue) {
    const text = span(r);
    if (typeof r.text === "string" && r.text) lines.push("Not read: “" + (r.text.length <= LONGEST_GAP ? r.text : r.text.slice(0, LONGEST_GAP) + "…") + "”");
    else if (text) lines.push("Not understood: “" + text + "”");
  }
  for (const f of gap.faults) lines.push("Fault: " + f);
  return [...new Set(lines)];
}
/** Warns before a match about cards that are not fully read. */
export const unreadNote = (cards: number) =>
  cards === 1 ? "1 card in these decks is not fully read. Its unread lines do nothing."
    : cards + " cards in these decks are not fully read. Those lines do nothing.";
