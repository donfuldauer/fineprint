# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Control
## Every screen of the interface with stand-in data. Run the scene and use the list at the lower
## left, or name a screen: tools/shot.sh res://lab/ui.tscn out.png 1.2 "id=hud4" 960x540
##   id=home play gallery cosmetics settings help error
##   id=hud hud2 hud4 spectate wait emotes log inspect banner toast pause concede zone detail handoff gameover sideboard
##   id=<CHOICE_TYPE>, with v=<variant>, pick=OBJ_1,PLAYER_2 and press=<button label>
##     about=<text of the asking card> beside=OBJ_7,OBJ_9
##   also: place=vesper scale=1.4 won=0|draw match=1 open=ixaru keys=1 still=1 own=1

const MENUS: Array[String] = ["home", "play", "gallery", "cosmetics", "settings", "help", "error"]
const TABLE: Array[String] = ["hud", "hud2", "hud4", "spectate", "wait", "emotes", "log", "inspect", "banner", "toast", "pause", "concede", "zone", "detail", "handoff", "gameover", "sideboard"]
const CARD := preload("res://lab/ui_card.tscn")

var _options := {}
var _shown: Control
var _painted := {}

func _ready() -> void:
	UiKit.portrait = _portrait
	UiKit.glyph = _glyph
	if get_parent() == get_tree().root and _options.is_empty() and get_tree().current_scene == self:
		_picker()
		open("home")

func shot_setup(options: Dictionary) -> void:
	_options = options
	if options.get("still", "") == "1": UiKit.still = true
	UiKit.by_keyboard = options.get("keys", "") == "1"
	UiKit.text_scale = float(options.get("scale", "1"))
	open(options.get("id", "home"))

func _picker() -> void:
	var pick := OptionButton.new()
	pick.theme = UiKit.THEME
	for id: String in MENUS + TABLE + Array(ChoicePanel.KINDS.keys()) + UiSamples.data.variants.keys(): pick.add_item(id)
	pick.item_selected.connect(func(i: int) -> void: open(pick.get_item_text(i)))
	pick.set_anchors_and_offsets_preset(PRESET_BOTTOM_LEFT)
	pick.modulate.a = 0.5
	pick.z_index = 50
	add_child(pick)

func open(id: String) -> void:
	if _shown: _shown.queue_free()
	var place: String = _options.get("place", "ziggurat")
	var back := (%Back as CanvasItem).material as ShaderMaterial
	back.set_shader_parameter(&"picture", load("res://ui/pictures/place_%s.webp" % place))
	var menu := id in MENUS
	back.set_shader_parameter(&"blur", 2.0 if menu or id in ["zone", "detail", "handoff", "gameover", "sideboard"] else 9.0)
	back.set_shader_parameter(&"grade", Vector2.ONE if menu or id in ["zone", "detail", "handoff", "gameover", "sideboard"] else Vector2(0.8, 0.42))
	if menu: _menu(id)
	elif id in TABLE: _table(id)
	else: _choice(id.get_slice(":", 0), _options.get("v", id.get_slice(":", 1) if ":" in id else ""))

func _show(control: Control) -> void:
	_shown = control
	add_child(control)

func _menu(id: String) -> void:
	var menus := (load("res://ui/menus.tscn") as PackedScene).instantiate() as Control
	var state := UiSamples.menu()
	state.resumable = "resume" in _options
	if "own" in _options:
		state.collection = "My Cards"
		state.imported = true
		state.aside = 12
	state.settings.text_scale = UiKit.text_scale
	state.settings.reduced_motion = UiKit.still
	_show(menus)
	menus.call(&"show_screen", "home" if id == "error" else id, state)
	if id == "error": menus.call(&"error", "The card database could not be read. The showcase set is still in use.")
	if id == "gallery" and "open" in _options: menus.call(&"open_card", "lumen." + str(_options.open))

func _hud(state: UiTypes.HudState) -> Hud:
	var hud := (load("res://ui/hud.tscn") as PackedScene).instantiate() as Hud
	_show(hud)
	hud.update_state(state)
	for s: Array in [["menu", hud.menu_requested], ["concede", hud.concede_requested], ["reveal", hud.reveal_requested], ["rematch", hud.rematch_requested], ["leave", hud.leave_requested]]: (s[1] as Signal).connect(print.bind(s[0]))
	return hud

func _table(id: String) -> void:
	var state := UiSamples.table({"hud4": 3, "hud2": 2}.get(id, 1))
	if id.begins_with("hud") and "nostack" not in _options: state.stack = UiSamples.stack()
	if id in ["spectate", "wait"]: state.status = "Countess is thinking"
	if id == "wait": state.mine = false
	if id == "spectate":
		state.spectating = true
		state.hands = false
		state.stack = UiSamples.stack().slice(1)
	var hud := _hud(state)
	match id:
		"hud", "hud2", "hud4": hud.decision(ChoicePanel.create(UiSamples.request("PRIORITY_ACTION"), UiSamples.context(print, {"stack": state.stack.size()})))
		"emotes": hud.open_wheel(true)
		"log": hud.open_log(true)
		"pause": hud.open_menu()
		"concede": AskSheet.ask(hud, "Concede this match?", "Your opponents win and the match ends now.", "Concede", print.bind("concede"), true)
		"inspect": hud.inspect(UiSamples.face("kaida_nine"), hud.size * Vector2(float(_options.get("x", 0.5)), float(_options.get("y", 0.6))), ["2 damage marked", "Attacks Wren"])
		"banner": hud.banner("Your turn", "Turn 7", "mine")
		"toast":
			hud.toast("Wren gains 3 life")
			hud.toast("That creature cannot attack this turn.", "error")
		"zone":
			var faces: Array[CardFace] = []
			for slug: String in ["sanguine_courtier", "rite_of_ashen_roses", "mourning_moth", "duskfen", "vesper_duelist"]: faces.append(UiSamples.face(slug))
			hud.zone("Countess’s graveyard", faces)
		"detail":
			var face := UiSamples.face(_options.get("card", "countess_orsolya")).duplicate() as CardFace
			face.power = 5
			face.toughness = 5
			hud.detail(face, ["Gets +1/+1 from Sunken Sanctum", "Attacking Wren"])
		"handoff": hud.handoff("Tamsin")
		"gameover":
			var won: String = _options.get("won", "1")
			var r := UiTypes.GameOver.new()
			r.result = -1 if won == "0" else 0 if won == "draw" else 1
			r.title = ["Defeat", "Draw", "Victory"][r.result + 1]
			r.reason = "Your life total reached zero." if r.result < 0 else "Countess ran out of life on turn 9."
			r.turns = 9
			r.hash = "9f31c2d8a7e4b016"
			r.stats = [["Damage dealt", "24"], ["Spells cast", "11"], ["Biggest hit", "9"]]
			if "match" in _options:
				r.score = "You lead 1–0"
				r.goes_on = true
			hud.game_over(r)
		"sideboard": print(await hud.sideboard(UiSamples.sideboard("cover" in _options)))

func _choice(kind: String, variant: String) -> void:
	var state := UiSamples.table(1)
	if kind == "DECLARE_ATTACKERS" or kind == "DECLARE_BLOCKERS": state.step = kind
	state.mine = kind != "DECLARE_BLOCKERS"
	var hud := _hud(state)
	var change: Dictionary = UiSamples.data.variants.get(kind + ":" + variant, {})
	var ctx: Dictionary = change.get("ctx", UiSamples.data.samples[kind].get("ctx", {}))
	var context := UiSamples.context(print, ctx)
	if "about" in _options: context.about = {"name": "Test Herald", "text": _options.about}
	context.beside = Array(str(_options.get("beside", "")).split(",", false))
	var panel := ChoicePanel.create(UiSamples.request(kind, change), context)
	hud.decision(panel)
	for key in str(_options.get("pick", "")).split(",", false): panel.pick(key)
	for label in str(_options.get("press", "")).split(",", false):
		for b in UiKit.buttons(panel): if label in (b.accessibility_name if b.accessibility_name else (b as Button).text):
			b.pressed.emit()
			break

# ------------------------------------------------------------- stand-in pictures

func _glyph(symbol: String, _size: int) -> Texture2D:
	var path := "res://lab/ui_glyphs/%s.png" % symbol
	return load(path) if ResourceLoader.exists(path) else null

func _portrait(face: CardFace, width: int) -> Texture2D:
	if DisplayServer.get_name() == "headless": return null
	var key := "%s %s %d" % [face.art, face.style, width]
	if key in _painted: return _painted[key]
	var view := SubViewport.new()
	view.size = Vector2i(width, roundi(width * 1.4))
	view.transparent_bg = true
	view.render_target_update_mode = SubViewport.UPDATE_ONCE
	var card := CARD.instantiate()
	view.add_child(card)
	add_child(view)
	card.call(&"paint", face, width)
	await RenderingServer.frame_post_draw
	await RenderingServer.frame_post_draw
	var picture := view.get_texture().get_image()
	picture.generate_mipmaps()
	view.queue_free()
	_painted[key] = ImageTexture.create_from_image(picture)
	return _painted[key]
