# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name DecisionPanel
extends PanelContainer
## One pending choice as a panel that is complete on its own, with the keyboard and a screen reader,
## and that the 3D table can drive too. All twenty choice types are covered.
## ui/decisions/decision_panel.gd has the factory `static func create(request, context, advice)`.

## Halos, badges or links changed.
signal changed

var kind := ""
## "dock" panels sit at the lower right, "wide" ones open as a centred sheet with cards.
var layout := "dock"

## The table reports a click on "OBJ_n" or "PLAYER_n". False when this choice has no use for it.
func pick(_id: String) -> bool: return false
## Id to halo name.
func halos() -> Dictionary: return {}
## Id to selection order.
func badges() -> Dictionary: return {}
## [{ from, to, style }] with style target, attack or block.
func links() -> Array[Dictionary]: return []
## The obvious confirmation, bound to Space and Enter. False when incomplete.
func confirm() -> bool: return false
