# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name TriggerRow
extends GlassPanel
## A trigger in the list that sets their order.

func _init() -> void: super()

func fill(info: UiTypes.TriggerInfo) -> TriggerRow:
	var text := info.line()
	theme_type_variation = &"GlassNote"
	accessibility_name = text
	OptionRow.lead(%Art, info.face, "triggered")
	(%Words as Control).add_child(UiKit.rich(" ".join([info.name, info.differs()]).strip_edges(), &"RichProse", 16))
	if info.text: (%Words as Control).add_child(UiKit.rich(info.text, &"RichHint", 13))
	(%Up as UiButton).named("Move up: " + text)
	(%Down as UiButton).named("Move down: " + text)
	return self

func place(at: int, count: int) -> void:
	(%Place as Label).text = str(at + 1)
	(%First as Control).visible = at == 0
	accessibility_description = "Resolves %s of %d" % ["first" if at == 0 else "as number %d" % (at + 1), count]
	(%Up as UiButton).disabled = at == 0
	(%Down as UiButton).disabled = at == count - 1
