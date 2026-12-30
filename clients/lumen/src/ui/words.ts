// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardFace } from "../contracts";

/** Plain-language help. Wording is Lumen's own, not rules text. */
export const KEYWORDS: Record<string, [name: string, help: string]> = {
  FLYING: ["Flying", "Only creatures with flying or reach can block it."],
  REACH: ["Reach", "Can block creatures with flying."],
  VIGILANCE: ["Vigilance", "Attacks without tapping, so it can still block next turn."],
  TRAMPLE: ["Trample", "Damage beyond what its blockers need carries over to the player."],
  LIFELINK: ["Lifelink", "Damage it deals also heals its controller by the same amount."],
  DEATHTOUCH: ["Deathtouch", "Any damage it deals to a creature is enough to destroy it."],
  FIRST_STRIKE: ["First strike", "Deals its combat damage before creatures without it."],
  DOUBLE_STRIKE: ["Double strike", "Deals combat damage twice: first early, then with everyone else."],
  HASTE: ["Haste", "Can attack and tap on the turn it arrives."],
  INDESTRUCTIBLE: ["Indestructible", "Damage and “destroy” effects do not remove it. Exile still does."],
  HEXPROOF: ["Hexproof", "Opponents cannot target it with spells or abilities."],
  DEFENDER: ["Defender", "Cannot attack, but blocks as usual."],
  MENACE: ["Menace", "Must be blocked by two or more creatures, or not at all."],
  FLASH: ["Flash", "Can be cast whenever you could cast an instant."],
  WARD: ["Ward", "Opponents pay extra to target it, or their spell is countered."],
};

/** Keywords that a face prints. Reads whole words at the start of a clause only. */
export function keywordsOf(face: CardFace): string[] {
  const text = face.text.toLowerCase();
  return Object.keys(KEYWORDS).filter((id) =>
    new RegExp("(^|[\\n,.;] ?)" + KEYWORDS[id][0].toLowerCase() + "\\b").test(text));
}

export interface Phase { id: string; name: string; steps: string[] }
/** Five beats of a turn. Each lists the engine step or phase ids that belong to it. */
export const PHASES: Phase[] = [
  { id: "begin", name: "Beginning", steps: ["UNTAP", "UPKEEP", "DRAW"] },
  { id: "main1", name: "Main phase", steps: ["PRECOMBAT_MAIN"] },
  { id: "combat", name: "Combat", steps: ["BEGINNING_OF_COMBAT", "DECLARE_ATTACKERS", "DECLARE_BLOCKERS", "COMBAT_DAMAGE", "END_OF_COMBAT"] },
  { id: "main2", name: "Second main", steps: ["POSTCOMBAT_MAIN"] },
  { id: "end", name: "End", steps: ["END", "CLEANUP"] },
];
const STEP_NAMES: Record<string, string> = {
  UNTAP: "Untap", UPKEEP: "Upkeep", DRAW: "Draw", PRECOMBAT_MAIN: "Main phase", MAIN: "Main phase",
  BEGINNING_OF_COMBAT: "Combat begins", DECLARE_ATTACKERS: "Attackers", DECLARE_BLOCKERS: "Blockers",
  FIRST_STRIKE_DAMAGE: "First strike", COMBAT_DAMAGE: "Damage", END_OF_COMBAT: "Combat ends",
  POSTCOMBAT_MAIN: "Second main", END: "End step", CLEANUP: "Cleanup",
};
export const stepName = (step: string) =>
  STEP_NAMES[step] ?? (step ? step.charAt(0) + step.slice(1).toLowerCase().replace(/_/g, " ") : "Setting up");
export const phaseIndex = (step: string) =>
  step === "FIRST_STRIKE_DAMAGE" || step === "COMBAT" ? 2 : PHASES.findIndex((p) => p.steps.includes(step));

/** What passing with an empty stack leads to when everyone else passes too. */
export function passLabel(step: string, mine: boolean): [label: string, hint: string] {
  const next: Record<string, string> = {
    UPKEEP: "To draw", DRAW: "To main phase", PRECOMBAT_MAIN: "To combat", BEGINNING_OF_COMBAT: "To attackers",
    DECLARE_ATTACKERS: "To blockers", DECLARE_BLOCKERS: "To damage", FIRST_STRIKE_DAMAGE: "To damage",
    COMBAT_DAMAGE: "End combat", END_OF_COMBAT: "To second main", POSTCOMBAT_MAIN: "To end step", END: "End turn",
  };
  if (!mine) return ["Pass", "No response"];
  return next[step] ? [next[step], "Pass priority"] : ["Pass", "Pass priority"];
}

/** An option that stands for a card: "2. Name [card.id] (note)". Null for any other text. */
export function cardOption(text: string): { name: string; id: string; about: string } | null {
  const m = /^\d+\. (.+) \[([^[\]\s]+)\](?: \((.+)\))?$/.exec(text);
  return m && { name: m[1], id: m[2], about: m[3] ? m[3][0].toUpperCase() + m[3].slice(1) : "" };
}
