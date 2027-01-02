# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name UiSamples
extends RefCounted
## Stand-in data for the interface lab and tests: an invented showcase set, a table and one request
## for every kind of choice.

const PLAYERS: Array[String] = ["", "Wren", "Countess", "Kaida", "Oracle", "Tamsin", "Bram", "Ivo", "Sol"]
const HEROES: Array[String] = ["", "ixaru", "countess_orsolya", "kaida_nine", "nyxaltis", "sunspire_lancer", "chrome_ronin", "meridian_oracle", "belfry_keeper"]

static var data: Dictionary = ChoicePanel.whole(JSON.parse_string(FileAccess.get_file_as_string("res://lab/ui_samples.json")))
static var faces := _faces()

static func _faces() -> Array[CardFace]:
	var out: Array[CardFace] = []
	for deck: Dictionary in data.sets.values(): for row: Array in deck.cards:
		var f := CardFace.new()
		f.art = row[0]
		f.id = "lumen." + f.art
		f.name = row[1]
		f.cost = row[2]
		f.type_line = row[3]
		f.has_stats = row[4] != ""
		if f.has_stats:
			f.power = int(row[4].get_slice("/", 0))
			f.toughness = int(row[4].get_slice("/", 1))
			f.base_power = f.power
			f.base_toughness = f.toughness
		f.text = row[5]
		f.rarity = row[6]
		f.flavor = row[7] if row.size() > 7 else ""
		f.foil = f.rarity == "mythic"
		for c in "WUBRG": if f.cost.contains(c): f.colors.append(c)
		for t in f.type_line.get_slice(" — ", 0).to_upper().split(" "): if t != "LEGENDARY": f.types.append(t)
		out.append(f)
	for row: Array in data.lands:
		var f := CardFace.new()
		f.art = row[0]
		f.id = "lumen." + f.art
		f.name = row[1]
		f.land_colors = [row[2]]
		f.type_line = "Land — " + row[3]
		f.text = "{T}: Add {%s}." % row[2]
		f.types = ["LAND"]
		f.style = "borderless"
		out.append(f)
	return out

static func face(slug: String) -> CardFace:
	for f in faces: if f.art == slug: return f
	return null

static func object(key: String) -> CardFace: return face(data.objects.get(key.trim_prefix("OBJ_"), ""))

static func label(key: String) -> String:
	if key.begins_with("PLAYER_"): return PLAYERS[int(key.trim_prefix("PLAYER_"))]
	return object(key).name if object(key) else "Card"

static func request(kind: String, change := {}) -> Dictionary:
	var s := (data.samples[kind] as Dictionary).merged(change, true)
	return {"choiceType": kind, "payload": s.payload, "requestId": 7, "chooser": 1, "reason": {"cr": "", "source": s.get("source")}, "min": s.get("min", 0), "max": s.get("max", 4),
		"hidden": false, "revealTo": [], "defaultOnTimeout": "passPriority", "options": s.get("options", {})}

static func context(send: Callable, change := {}) -> UiTypes.DecisionContext:
	var c := UiTypes.DecisionContext.new()
	c.label = label
	c.face = object
	c.avatar = func(id: String) -> String: return HEROES[id.to_int()]
	c.ability = func(key: String, _id: String) -> String:
		var f := object(key)
		return "Add {%s}" % f.land_colors[0] if f and f.land_colors else "Tap: add one mana"
	c.legal = func(_answer: Variant) -> Dictionary: return {"legal": true, "failures": [], "redacted": false, "invalidChoice": false}
	c.can_mulligan = change.get("canMulligan", true)
	c.kinds.assign(change.get("kinds", {}))
	c.casting = change.get("casting", "")
	if change.get("cancel", false): c.cancel = func() -> void: print("cancel")
	if "legal" in change: c.legal = change.legal
	c.stack = change.get("stack", 0)
	c.step = change.get("step", "PRECOMBAT_MAIN")
	c.mine = true
	c.send = send
	return c

static func seat(n: int) -> UiTypes.SeatState:
	var s := UiTypes.SeatState.new()
	s.id = "PLAYER_%d" % n
	s.name = PLAYERS[n]
	s.avatar = HEROES[n]
	s.mine = n == 1
	s.human = s.mine
	s.life = 20 - n * 2 + (1 if s.mine else 0)
	s.hand = 7 - n % 4
	s.library = 46 - n
	s.graveyard = 3 if n % 3 else 0
	s.active = s.mine
	s.priority = s.mine
	return s

static func table(foes: int) -> UiTypes.HudState:
	var t := UiTypes.HudState.new()
	for n in range(1, foes + 2): t.seats.append(seat(n))
	t.seats[0].mana = [{"color": "G", "amount": 2}, {"color": "W", "amount": 1}]
	t.seats[0].exile = 1
	if foes > 1:
		t.seats[2].life = 4
		t.seats[2].counters = {"POISON": 3}
	if foes > 4:
		t.seats[5].lost = true
		t.seats[5].life = 0
	t.turn = 7
	t.mine = true
	t.step = "PRECOMBAT_MAIN"
	t.hands = true
	t.can_concede = true
	t.log = [
		{"id": 1, "text": "The match begins. Wren takes the first turn.", "tone": "system"}, {"id": 2, "text": "Wren plays Greenhollow.", "tone": "mine"}, {"id": 3, "text": "Wren casts Bramblehide Cub for {G}.", "tone": "mine"},
		{"id": 4, "text": "Countess casts Sanguine Courtier for {2}{B}.", "tone": "theirs"}, {"id": 5, "text": "Sanguine Courtier attacks Wren. Wren loses 3 life.", "tone": "theirs"}, {"id": 6, "text": "Wren casts Gilded Antlerking for {2}{G}{W}.", "tone": "mine"},
	]
	return t

static func stack() -> Array[UiTypes.StackItem]:
	var out: Array[UiTypes.StackItem] = []
	for row: Array in [["a", "Null Route", "spell", "Countess", "null_route", ["Overvolt"]], ["b", "Overvolt", "spell", "Wren", "overvolt", ["Sanguine Courtier"]], ["c", "Umbral Refractor", "triggered", "Countess", "umbral_refractor", []]]:
		var i := UiTypes.StackItem.new()
		i.key = row[0]
		i.title = row[1]
		i.kind = row[2]
		i.controller = row[3]
		i.mine = i.controller == "Wren"
		i.face = face(row[4])
		i.targets = row[5]
		out.append(i)
	return out

static func menu() -> UiTypes.MenuState:
	var m := UiTypes.MenuState.new()
	for id: String in data.sets:
		var s: Dictionary = data.sets[id]
		var d := UiTypes.DeckListing.new()
		d.id = id
		d.name = s.name
		d.description = s.blurb
		d.colors = s.colors
		d.hero = s.hero
		d.deck = {"main": (s.cards as Array).map(func(c: Array) -> Dictionary: return {"cardDefId": "lumen." + c[0], "count": 4}), "sideboard": []}
		m.decks.append(d)
	m.decks_for = func(_format: String) -> Dictionary: return {"decks": m.decks, "defaults": PackedInt32Array([0, 1, 2, 3, 0, 1, 2, 3])}
	for row: Array in [["core-duel", "Duel", "Two players, 20 life, 60 cards.", 2, 2], ["core-free-for-all", "Free for all", "Everyone against everyone.", 3, 30]]:
		var f := UiTypes.FormatInfo.new()
		f.id = row[0]
		f.name = row[1]
		f.blurb = row[2]
		f.min_players = row[3]
		f.max_players = row[4]
		m.formats.append(f)
	m.cards = faces
	m.collection = "Showcase set"
	m.loadout = UiTypes.Loadout.new()
	m.loadout.name = "Wren"
	m.settings = UiTypes.Settings.new()
	m.settings.volumes = {"master": 0.8, "music": 0.6, "effects": 0.8, "ambience": 0.5}
	return m

static func sideboard(cover := false) -> UiTypes.SideboardRequest:
	var rows := func(slugs: Array, count: int) -> Array: return slugs.map(func(slug: String) -> Dictionary: return {"cardDefId": slug, "count": count})
	var out := UiTypes.SideboardRequest.new()
	out.player = "Wren"
	out.cover = cover
	out.title = "Before game 2"
	out.score = "Countess leads 1–0"
	out.action = "Start game 2"
	out.deck = {"main": rows.call(["sanguine_courtier", "vesper_duelist", "mourning_moth", "rite_of_ashen_roses", "duskfen"], 4), "sideboard": rows.call(["countess_orsolya", "kaida_nine"], 2)}
	out.original = out.deck
	out.face = face
	out.check = func(_deck: Dictionary) -> Dictionary: return {"valid": true, "errors": []}
	out.opponent = "Countess"
	return out
