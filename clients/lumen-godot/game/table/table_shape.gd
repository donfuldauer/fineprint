# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name TableShape
extends Resource
## Measures of the table for a kind of window: distances from the middle, in cards.

## Half of the width that cards may use.
@export var half := 6.7
@export var creatures := 1.36
## Lands and everything else.
@export var others := 3.1
@export var far_creatures := -1.12
@export var far_others := -3.02
## Where the newest spell stands.
@export var stack := 4.1
