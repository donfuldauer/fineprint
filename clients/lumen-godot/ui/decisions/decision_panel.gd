# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name ChoicePanel
extends DecisionPanel
## The frame that every choice shares: heading, body, main action, selection and the bridge to the
## table. `create` picks the script in ui/decisions/kinds that fills it.
##
## Requests and answers have the engine's JSON form. All numbers stay integers.

const KINDS: Dictionary[String, String] = {
	"PRIORITY_ACTION": "priority", "CHOOSE_MODES": "modes", "CHOOSE_COSTS_AND_X": "costs", "CHOOSE_TARGETS": "targets",
	"DIVIDE_VALUE": "divide", "PAY_MANA_AND_COSTS": "pay", "DECLARE_ATTACKERS": "attackers", "DECLARE_BLOCKERS": "blockers",
	"ORDER_SIMULTANEOUS_TRIGGERS": "triggers", "CHOOSE_OPTIONAL_TRIGGER": "optional", "CHOOSE_REPLACEMENT_EFFECT": "replacement",
	"SELECT_OBJECTS_FROM_ZONE": "select", "ORDER_CARDS": "order_cards", "CHOOSE_PLAYER": "player", "CHOOSE_OPTION_OR_VALUE": "value",
	"CHOOSE_CARD_NAME": "card_name", "CHOOSE_UNTAP_SET": "untap", "SHORTCUT_RESPONSE": "shortcut", "MULLIGAN_DECISION": "mulligan",
	"PREGAME_ACTION": "pregame",
}
const DOCK := preload("res://ui/decisions/dock.tscn")
const WIDE := preload("res://ui/decisions/wide.tscn")
const CARD := preload("res://ui/decisions/pick_card.tscn")
const SEARCH := preload("res://ui/parts/search_field.tscn")
## Loaded on first use, because its script needs this one.
static var _row_scene: PackedScene

## A finished panel. `advice` is the engine's advice for this choice, or empty.
static func create(request: Dictionary, context: UiTypes.DecisionContext, advice: Dictionary = {}) -> DecisionPanel:
	var type: String = request.get("choiceType", "")
	if type not in KINDS:
		push_error("Unknown choice type: " + type)
		return null
	var panel := (load("res://ui/decisions/kinds/%s.gd" % KINDS[type]) as GDScript).new() as ChoicePanel
	panel._setup(request, context, advice)
	return panel

## The list was put away or brought back.
signal folded

## What a row or a card in a list shows.
class Option:
	var label := ""
	## Text with symbols, when it differs from the label.
	var rich := ""
	var sub := ""
	var end := ""
	## "OBJ_n" or "PLAYER_n". Pointing at the option lights that thing on the table.
	var key := ""
	var face: CardFace
	var icon := ""
	## Illustration of a player, shown in place of the icon.
	var avatar := ""
	var style: StringName = &"RichStrong"
	var glyph_size := 16
	var press: Callable

## An ordered selection with a lower and an upper bound. Holds positions in `items`.
class Selection:
	var items: Array
	var low: int
	var high: int
	var chosen: Array[int] = []
	func _init(items_: Array, low_: int, high_: int) -> void:
		items = items_
		low = low_
		high = high_
	## "added", "removed" or "full".
	func toggle(i: int) -> String:
		if i in chosen:
			chosen.erase(i)
			return "removed"
		if high == 1: chosen.clear()
		elif chosen.size() >= high: return "full"
		if high <= 0: return "full"
		chosen.append(i)
		return "added"
	func order(i: int) -> int: return chosen.find(i) + 1
	func values() -> Array: return chosen.map(func(i: int) -> Variant: return items[i])
	func complete() -> bool: return chosen.size() >= low and chosen.size() <= high
	func missing() -> int: return low - chosen.size()

var q: Dictionary
var payload: Dictionary
var ctx: UiTypes.DecisionContext
var advice: Dictionary
var low: int
var high: int
var source := ""

var frame: Control
var body: VBoxContainer
var _updates: Array[Callable] = []
var _pointed := ""
var _sent_at := -10_000
var _gone := false
var _check := 0
var _ready_to_confirm := false

# -------------------------------------------------- what a kind of choice fills in

func _layout() -> String: return "dock"
## Fills the frame.
func _build() -> void: pass
## { text, hint, ready } of the main button. Empty for choices that act at once.
func _main() -> Dictionary: return {}
func _submit() -> void: pass
func _on_pick(_key: String) -> bool: return false
func _halos() -> Dictionary: return {}

# ---------------------------------------------------------------- DecisionPanel

func pick(id: String) -> bool: return not _is_gone() and _on_pick(id)

func halos() -> Dictionary:
	var out := {}
	if source: out[source] = "source"
	out.merge(_halos(), true)
	if _pointed in out and out[_pointed] != "selected": out[_pointed] = "source"
	return out

func confirm() -> bool:
	if _is_gone() or not _ready_to_confirm: return false
	_submit()
	return true

## The choice is over. Nothing in this panel acts any more.
func dispose() -> void:
	_gone = true
	if get_parent(): get_parent().remove_child(self)
	queue_free()

func _is_gone() -> bool: return _gone or is_queued_for_deletion()

# -------------------------------------------------------------------- building

func _setup(request: Dictionary, context: UiTypes.DecisionContext, advice_: Dictionary) -> void:
	q = whole(request)
	ctx = context
	advice = advice_
	kind = q.choiceType
	payload = q.get("payload", {})
	low = q.get("min", 0)
	high = q.get("max", 0)
	var reason: Dictionary = q.get("reason", {})
	if reason.get("source") != null: source = object_key(reason.source)
	name = "Choice"
	theme = UiKit.THEME
	layout = _layout()
	frame = (DOCK if layout == "dock" else WIDE).instantiate()
	add_child(frame)
	body = part("Body")
	(part("Primary") as BaseButton).pressed.connect(confirm)
	if layout == "dock": (part("Folder") as UiButton).pressed.connect(func() -> void: _fold(body.get_meta(&"folded", false) == false))
	else:
		mouse_filter = MOUSE_FILTER_STOP
		set_anchors_preset(PRESET_FULL_RECT)
	_build()
	if ctx.cancel.is_valid(): part("Extras").move_child(extra("Take back", ctx.cancel, "ui.back"), 0)
	refresh(true)

func part(unique: String) -> Control: return frame.get_node("%" + unique)

func _ready() -> void:
	resized.connect(_fit)
	if layout == "dock": (part("Scroll").get_parent() as Control).minimum_size_changed.connect(_fit)
	_fit()
	if layout == "wide" and not UiKit.still:
		modulate.a = 0.0
		create_tween().tween_property(self, ^"modulate:a", 1.0, 0.35)
	elif layout == "dock": UiKit.enter(self, 0.0, Vector2(26, 0), 0.4)

## The list of a docked choice scrolls before the panel covers too much of the table.
func _fit() -> void:
	if layout != "dock": return
	if part("Title") is Label and (UiKit.low(self) or UiKit.phone(self)):
		(part("Title") as Label).autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
		part("Title").size_flags_horizontal = SIZE_EXPAND_FILL
	for line: Control in part("Head").get_children(): if line is Label: UiKit.tight(line, 15, 1.2)
	if part("Title") is Label: UiKit.tight(part("Title"), 17, 1.15)
	# Less brass and more list on a low screen.
	var pad := Vector2(12.8, 9.6) if UiKit.low(self) else Vector2(18.4, 16.4)
	var glass := part("Sheet").get_theme_stylebox(&"panel").duplicate() as StyleBox
	for side: Side in [SIDE_LEFT, SIDE_RIGHT]: glass.set_content_margin(side, pad.x)
	for side: Side in [SIDE_TOP, SIDE_BOTTOM]: glass.set_content_margin(side, pad.y)
	part("Sheet").add_theme_stylebox_override(&"panel", glass)
	var tall := get_viewport_rect().size.y
	var most := tall - 176.0 if UiKit.low(self) else tall * 0.4 if UiKit.phone(self) else minf(tall * 0.52, 480.0)
	var scroll := part("Scroll") as FitScroll
	var rest := (scroll.get_parent() as Control).get_combined_minimum_size().y - scroll.get_combined_minimum_size().y
	# A few pixels too many are no reason for a scroll bar.
	var needs := (body.get_combined_minimum_size().y) - (most - pad.y * 2.0 - rest)
	scroll.most = maxf(most - pad.y * 2.0 - rest + (needs if needs < 14.0 and not UiKit.low(self) else 0.0), 48.0 if UiKit.low(self) else 90.0)

## Runs now and after every change.
func watch(update: Callable) -> void:
	_updates.append(update)
	update.call()

func refresh(quiet := false) -> void:
	(part("Alert") as Label).hide()
	for update in _updates: update.call()
	var state := _main()
	_ready_to_confirm = state.get("ready", false)
	if state: (part("Primary") as PrimaryButton).say(state.text, state.get("hint", ""), _ready_to_confirm)
	else: part("Primary").hide()
	part("Extras").visible = part("Extras").get_children().any(func(c: Control) -> bool: return c.visible)
	if layout == "dock": part("Foot").visible = not state.is_empty()
	if not quiet: changed.emit()

func title(text: String) -> void:
	(part("Title") as Label).text = text
	accessibility_name = text

## Tells a screen reader what a click did. Nothing is shown.
func say(text: String) -> void: (part("Live") as Label).text = text

func fail(text: String) -> void:
	var alert := part("Alert") as Label
	alert.text = text
	alert.show()
	UiKit.sfx("ui.error")
	var foot := part("Foot")
	if UiKit.still or not is_inside_tree(): return
	foot.offset_transform_enabled = true
	var t := foot.create_tween()
	for x: float in [-7.0, 5.0, 0.0]: t.tween_property(foot, ^"offset_transform_position:x", x, 0.11)

## Sends once. A refused answer leaves this panel in place, so it becomes usable again.
func submit(answer: Variant) -> void:
	if _is_gone() or Time.get_ticks_msec() - _sent_at < 900: return
	_sent_at = Time.get_ticks_msec()
	ctx.send.call(whole(answer))

func note(text: String, style: StringName = &"") -> RichTextLabel:
	var out := UiKit.rich(text, style if style else &"RichHint" if layout == "dock" else &"RichSheetHint", 15)
	if layout == "wide": out.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
	body.add_child(out)
	return out

func heading(text: String) -> void: body.add_child(UiKit.label(text, &"H3", true))

func extra(text: String, run: Callable, sfx := "ui.click") -> UiButton:
	var b := UiButton.make(text, run)
	b.sfx = sfx
	if layout == "dock":
		b.add_theme_font_size_override(&"font_size", 13)
		b.size_flags_horizontal = SIZE_EXPAND_FILL
	else: b.least = Vector2(118, 46)
	part("Extras").add_child(b)
	return b

## Says which spell or ability is asking, and what it does unless the panel tells that itself.
func origin(text := true) -> void:
	var lines := PackedStringArray()
	var about: String = str(q.get("reason", {}).get("cr", ""))
	if about.begins_with("Subgame "): lines.append(about.get_slice(" · ", 0))
	var asking: String = ctx.about.name if ctx.about else ctx.casting if ctx.casting else ctx.label.call(source) if source else ""
	if asking and asking != CardReading.UNKNOWN: lines.append(asking)
	for line in lines:
		var l := UiKit.label(line, &"From" if layout == "dock" else &"SheetFrom", true)
		if layout == "wide": l.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
		part("Head").add_child(l)
	if text and ctx.about and ctx.about.text: _says(ctx.about.text)

## What the asking card says, above the choice. A long text scrolls.
func _says(text: String) -> void:
	var words := UiKit.rich(text, &"RichHint" if layout == "dock" else &"RichSheetHint", 14)
	if layout == "wide": words.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
	words.size_flags_horizontal = SIZE_EXPAND_FILL
	var scroll := FitScroll.new()
	scroll.name = "Says"
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	scroll.most = 106.0
	if layout == "wide":
		scroll.custom_minimum_size.x = 640
		scroll.size_flags_horizontal = SIZE_SHRINK_CENTER
	scroll.add_child(words)
	part("Head").add_child(scroll)

## Words of an extra or another cost.
func cost_lines(label: String, object := "") -> PackedStringArray:
	return ctx.cost.call(label, object) if ctx.cost.is_valid() else PackedStringArray([label])

func list(label: String) -> VBoxContainer:
	var box := VBoxContainer.new()
	box.add_theme_constant_override(&"separation", 5)
	box.accessibility_name = label
	body.add_child(box)
	return box

func option(label: String, press: Callable, key := "", icon := "") -> Option:
	var o := Option.new()
	o.label = label
	o.press = press
	o.key = key
	o.face = face_of(key) if key else null
	o.icon = icon
	o.avatar = avatar_of(key)
	return o

func row(o: Option) -> OptionRow:
	if _row_scene == null: _row_scene = load("res://ui/decisions/option_row.tscn")
	var node := _row_scene.instantiate() as OptionRow
	node.fill(o)
	node.pressed.connect(o.press)
	point(node, o.key)
	return node

func card(o: Option, plain := false) -> PickCard:
	var node := CARD.instantiate() as PickCard
	node.fill(o, plain)
	if not plain: node.pressed.connect(o.press)
	point(node, o.key)
	return node

func chip(text: String, press: Callable) -> UiButton:
	var b := UiButton.make(text, press, &"Chip")
	b.least = Vector2(0, 30)
	b.toggle_mode = true
	b.pressed.connect(refresh.bind(true))
	return b

## Lights the thing on the table while its option is under the pointer or has the focus.
func point(node: Control, key: String) -> void:
	if not key: return
	var set_to := func(on: bool) -> void:
		if on: _pointed = key
		elif _pointed == key: _pointed = ""
		else: return
		changed.emit()
	node.mouse_entered.connect(set_to.bind(true))
	node.mouse_exited.connect(set_to.bind(false))
	node.focus_entered.connect(set_to.bind(true))
	node.focus_exited.connect(set_to.bind(false))

func search(label: String, placeholder: String, nodes: Array, texts: Array) -> void:
	var field := SEARCH.instantiate() as SearchField
	field.setup(label, placeholder)
	field.typed.connect(func(text: String) -> void:
		for i in nodes.size(): (nodes[i] as Control).visible = (texts[i] as String).to_lower().contains(text.strip_edges().to_lower()))
	if layout == "wide":
		field.custom_minimum_size.x = 320
		field.size_flags_horizontal = SIZE_SHRINK_CENTER
	body.add_child(field)
	body.move_child(field, -2)

## Lets the player put a long list away while they use the table.
func foldable(rows: int) -> void:
	part("Folder").show()
	(part("Folder") as UiButton).named("Show or hide the list", true)
	var tight := func() -> bool: return UiKit.low(self) or UiKit.phone(self)
	_fold(rows > 5 and not UiKit.by_keyboard)
	tree_entered.connect(func() -> void: if rows > 0 and tight.call() and not UiKit.by_keyboard: _fold(true), CONNECT_ONE_SHOT)

func _fold(away: bool) -> void:
	body.set_meta(&"folded", away)
	for child: Control in body.get_children(): if not child is RichTextLabel: child.visible = not away
	(part("Folder") as UiButton).symbol = "up" if away else "down"
	part("Folder").accessibility_description = "Hidden" if away else "Shown"
	folded.emit()

## Asks the engine quietly and shows a hint while the draft breaks a rule: the engine's reason, or `text`.
func check(answer: Callable, text: String) -> void:
	watch(func() -> void:
		_check += 1
		var ticket := _check
		_ask(ctx.legal, answer.call(), _warn.bind(ticket, text)))

func _warn(report: Dictionary, ticket: int, text: String) -> void:
	if ticket != _check: return
	var ok: bool = report.get("legal") == true
	var line := "" if ok else refusal(report, text)
	if not ok: (part("WarnText") as Label).text = line
	if part("Warn").visible != ok: return
	part("Warn").visible = not ok
	say(line)

## Why the engine refuses, in plain words, or `otherwise` when it gives no reason of its own.
static func refusal(report: Dictionary, otherwise: String) -> String:
	return UiWords.verdict(report) if report.get("failures") or report.get("redacted") == true else otherwise

## Static, and `done` is a method: a panel that is gone meanwhile does no harm, but a lambda of it would.
static func _ask(legal: Callable, answer: Variant, done: Callable) -> void:
	await (Engine.get_main_loop() as SceneTree).create_timer(0.09).timeout
	if not legal.is_valid(): return
	var report: Dictionary = await legal.call(whole(answer))
	if done.is_valid(): done.call(report)

# --------------------------------------------------------------------- helpers

static func object_key(id: int) -> String: return "OBJ_%d" % id
static func player_key(id: int) -> String: return "PLAYER_%d" % id
static func target_key(t: Dictionary) -> String: return object_key(t.object) if "object" in t else player_key(t.player)
func keys_of(ids: Array) -> Array[String]:
	var out: Array[String] = []
	for id: int in ids: out.append(object_key(id))
	return out

func avatar_of(key: String) -> String: return ctx.avatar.call(key) if key.begins_with("PLAYER") and ctx.avatar.is_valid() else ""
func face_of(key: String) -> CardFace: return ctx.face.call(key) as CardFace if ctx.face.is_valid() else null

## The engine's label of a trigger in words. Anything else stays the text that it is, without ids.
func trigger(text: String) -> UiTypes.TriggerInfo:
	var info: UiTypes.TriggerInfo = ctx.trigger.call(text) if ctx.trigger.is_valid() else null
	if info: return info
	info = UiTypes.TriggerInfo.new()
	info.name = CardReading.named(text, ctx.label)
	return info

## Names for a list of objects or players. Twins get a number so they stay distinct.
func names(keys: Array) -> Dictionary:
	var out := {}
	var total := {}
	var seen := {}
	for k: String in keys:
		if k in out: continue
		out[k] = ctx.label.call(k)
		total[out[k]] = total.get(out[k], 0) + 1
	for k: String in out:
		var n: String = out[k]
		seen[n] = seen.get(n, 0) + 1
		if total[n] > 1: out[k] = "%s · %d" % [n, seen[n]]
	return out

static func span(least: int, most: int, noun := "") -> String:
	var tail := " " + noun + ("" if most == 1 else "s") if noun else ""
	if least == most: return "Choose %d%s" % [least, tail]
	if least == 0: return "Choose up to %d%s" % [most, tail]
	return "Choose %d to %d%s" % [least, most, tail]

## Several parts of a cost read as one line: symbols stay, engine words become plain ones.
static func cost_text(cost: String) -> String:
	return UiWords.cost_text(cost)

## Plain JSON data. Parsers may deliver whole numbers as floats.
static func whole(v: Variant) -> Variant:
	if v is Array: return (v as Array).map(whole)
	if v is Dictionary:
		var out := {}
		for k: Variant in v: out[k] = whole(v[k])
		return out
	return int(v) if v is float and v == floorf(v) and absf(v) <= 9007199254740992.0 else v
