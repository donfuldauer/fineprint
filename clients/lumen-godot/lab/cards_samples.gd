# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardSamples
extends RefCounted
## Showcase cards with rules text long enough to test the type.

const ROWS: Array[Array] = [
	["ixaru", "Ixaru, the Rooted Sun", "{4}{G}{W}", "Legendary Creature — Titan", 7, 7, "mythic", "Vigilance, trample, indestructible", "The oldest temple was built around him, and then it was built out of him."],
	["dawnpetal_scout", "Dawnpetal Scout", "{W}", "Creature — Scout", 1, 2, "common", "Vigilance", "First light, first eyes."],
	["mossveil_caller", "Mossveil Caller", "{1}{G}", "Creature — Druid", 2, 2, "common", "When Mossveil Caller enters, create a 1/1 green Canopy Sprout creature token.", "She hums, and the moss remembers the tune."],
	["gilded_antlerking", "Gilded Antlerking", "{2}{G}{W}", "Creature — Elk Noble", 4, 4, "rare", "Vigilance, lifelink"],
	["verdant_surge", "Verdant Surge", "{G}", "Instant", null, null, "common", "Target creature gets +3/+3 until end of turn.", "The jungle does not ask twice."],
	["sunken_sanctum", "Sunken Sanctum", "{2}{W}", "Enchantment", null, null, "rare", "Creatures you control get +1/+1."],
	["gravewarden_acolyte", "Gravewarden Acolyte", "{B}", "Creature — Cleric", 1, 1, "common", "Deathtouch", "He digs with great tenderness."],
	["countess_orsolya", "Countess Orsolya Vane", "{3}{W}{B}", "Legendary Creature — Vampire Noble", 4, 4, "mythic", "Flying, lifelink", "“You were invited. You simply did not read the whole invitation.”"],
	["cathedral_gargoyle", "Cathedral Gargoyle", "{3}{W}", "Creature — Gargoyle", 2, 4, "rare", "Flying, indestructible"],
	["last_bell", "The Last Bell", "{3}{W}{B}", "Sorcery", null, null, "mythic", "Destroy all creatures.", "It has rung twice before. Nobody is left who heard it."],
	["gutterspark_runner", "Gutterspark Runner", "{R}", "Creature — Courier", 1, 1, "common", "Haste"],
	["chrome_ronin", "Chrome Ronin", "{1}{R}", "Creature — Warrior", 2, 2, "uncommon", "First strike"],
	["overvolt", "Overvolt", "{R}", "Instant", null, null, "common", "Overvolt deals 3 damage to any target."],
	["kaida_nine", "Kaida-9, Storm Circuit", "{3}{U}{R}", "Legendary Creature — Ghost Pilot", 5, 4, "mythic", "Flying, haste\nWhen Kaida-9 enters, it deals 3 damage to any target.", "Nine times deleted. Nine times back online."],
	["shardling", "Shardling", "{U}", "Creature — Elemental", 1, 1, "common", "Flying"],
	["facet_golem", "Facet Golem", "{3}", "Artifact Creature — Golem", 3, 3, "common", "", "It was carved from a silence so deep that it still listens for the first sound."],
	["hollow_leviathan", "Hollow Leviathan", "{4}{U}", "Creature — Leviathan", 5, 5, "rare", "Hexproof"],
	["lucid_reservoir", "Lucid Reservoir", "{2}", "Artifact", null, null, "common", "{T}: Add {C}."],
	["nyxaltis", "Nyxaltis, the Unlit Star", "{4}{U}{B}", "Legendary Creature — Eldritch Star", 6, 6, "mythic", "Flying, hexproof", "Astronomers mark it on their charts with a hole."],
	["sprout", "Canopy Sprout", "", "Token Creature — Plant", 1, 1, "common", ""],
	["bat", "Belfry Bat", "", "Token Creature — Bat", 1, 1, "common", "Flying"],
	["drone", "Scrap Drone", "", "Token Artifact Creature — Drone", 1, 1, "common", "Flying"],
	["sunfield", "Sunfield", "", "Basic Land — Plains", null, null, "common", "{T}: Add {W}."],
	["tidemere", "Tidemere", "", "Basic Land — Island", null, null, "common", "{T}: Add {U}."],
	["duskfen", "Duskfen", "", "Basic Land — Swamp", null, null, "common", "{T}: Add {B}."],
	["emberpeak", "Emberpeak", "", "Basic Land — Mountain", null, null, "common", "{T}: Add {R}."],
	["greenhollow", "Greenhollow", "", "Basic Land — Forest", null, null, "common", "{T}: Add {G}."],
	["lab_epic", "Archivist of the Seventeenth Unfinished Library", "{2/W}{X}{12}{U}{B}", "Legendary Artifact Creature — Shapeshifter Wizard Advisor", 12, 13, "rare",
		"Flash, ward {2}\nWhen Archivist of the Seventeenth Unfinished Library enters, look at the top five cards of your library. Put two of them into your hand and the rest on the bottom in a random order.\n{2}{U}, {T}: Return target creature to its owner's hand. If it had a counter on it, draw a card. (Tokens cease to exist.)\nAt the beginning of your end step, untap each land you control.", "A very long flavor text that should leave first."],
	["lab_blank", "Nameless Thing", "{1}{G}", "Creature — Beast", 3, 2, "common", "Trample"],
	["lab_storm", "Borrowed Lightning", "{U}{R}", "Instant", null, null, "uncommon", "Draw a card, then discard a card."],
	["lab_idol", "Idol of Small Hours", "{3}", "Artifact", null, null, "uncommon", "{T}: Add one mana of any color."],
	["lab_pact", "Pact of Paper Kings", "{1}{W}{B}", "Enchantment", null, null, "rare", "Whenever a creature dies, you gain 1 life."],
]
const LANDS := {"sunfield": "W", "tidemere": "U", "duskfen": "B", "emberpeak": "R", "greenhollow": "G"}
const TOKENS := {"sprout": ["G"], "bat": ["B"], "drone": []}

static func slugs() -> PackedStringArray:
	return PackedStringArray(ROWS.map(func(row: Array) -> String: return row[0]))

static func make(slug: String, style := "standard", foil := false) -> CardFace:
	var row: Array = ROWS[maxi(0, slugs().find(slug))]
	var face := CardFace.new()
	face.art = row[0]
	face.id = "lumen." + face.art
	face.name = row[1]
	face.cost = row[2]
	face.type_line = row[3]
	face.has_stats = row[4] != null
	if face.has_stats:
		face.power = row[4]
		face.toughness = row[5]
		face.base_power = row[4]
		face.base_toughness = row[5]
	face.rarity = row[6]
	face.text = row[7] if row.size() > 7 else ""
	face.flavor = row[8] if row.size() > 8 else ""
	face.style = style
	face.foil = foil
	face.token = face.art in TOKENS
	face.colors = PackedStringArray(TOKENS[face.art]) if face.token else PackedStringArray(Array("WUBRG".split("")).filter(func(c: String) -> bool: return c in face.cost))
	for word in face.type_line.get_slice(" — ", 0).to_upper().split(" "): if word not in ["LEGENDARY", "BASIC", "TOKEN"]: face.types.append(word)
	if face.art in LANDS: face.land_colors = [LANDS[face.art]]
	return face
