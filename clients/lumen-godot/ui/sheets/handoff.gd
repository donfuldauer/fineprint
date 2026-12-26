# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name HandoffSheet
extends UiSheet
## Hides the table until the next player holds the device.

signal accepted

func fill(player: String) -> void:
	(%Name as Label).text = player
	(%Ready as PrimaryButton).hint = "Only %s should be looking" % player
	(%Ready as PrimaryButton).pressed.connect(func() -> void:
		dismiss()
		accepted.emit())
