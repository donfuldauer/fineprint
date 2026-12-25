# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
@abstract class_name PrintPart
extends Control
## One piece of a printed face: a name, a cost, a rules box. Parts are placed on the 640 x 896 sheet
## of a style and are asked to redraw for each card.

@abstract func show_face(face: CardFace, status: CardStatus) -> void
