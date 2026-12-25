# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardArt
extends RefCounted
## An illustration and what the shaders need of it.

var picture: Texture2D
## White is near.
var depth: Texture2D
## Stained glass: color of each pane and distance to the lead. For pictures that were not cut, the
## generic pattern, which holds the centre of each pane instead of its color.
var cells: Texture2D
var generic_cells := false
