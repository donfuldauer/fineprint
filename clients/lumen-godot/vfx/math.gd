# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxMath
extends RefCounted
## Easing, colors and small helpers of the effects.

## 0..1 progress of x between a and b.
static func part(x: float, a: float, b: float) -> float: return clampf((x - a) / (b - a), 0.0, 1.0)
static func smooth(k: float) -> float: return k * k * (3.0 - 2.0 * k)
static func out_cubic(k: float) -> float: return 1.0 - pow(1.0 - k, 3.0)
static func out_expo(k: float) -> float: return 1.0 if k >= 1.0 else 1.0 - pow(2.0, -10.0 * k)
static func in_cubic(k: float) -> float: return k * k * k
static func in_quart(k: float) -> float: return k * k * k * k
static func in_out(k: float) -> float: return 4.0 * k * k * k if k < 0.5 else 1.0 - pow(2.0 - 2.0 * k, 3.0) / 2.0
static func out_back(k: float, s := 1.7) -> float: return 1.0 + (s + 1.0) * pow(k - 1.0, 3.0) + s * pow(k - 1.0, 2.0)
## Rises to 1 at `peak`, falls back to 0 at 1.
static func bump(k: float, peak := 0.3) -> float:
	return smooth(part(k, 0.0, peak)) if k < peak else 1.0 - smooth(part(k, peak, 1.0))

## A linear HDR color: a hex value pushed by an exposure factor. All colors in effect code are linear.
static func hdr(hex: int, k := 1.0) -> Color:
	var c := Color.hex(hex << 8 | 0xff).srgb_to_linear()
	return Color(c.r * k, c.g * k, c.b * k)
## The color at full strength, without its exposure.
static func pure(c: Color) -> Color:
	var top := maxf(maxf(c.r, maxf(c.g, c.b)), 0.001)
	return Color(c.r / top, c.g / top, c.b / top)
static func rgb(c: Color) -> Vector3: return Vector3(c.r, c.g, c.b)
static func at_height(p: Vector3, y: float) -> Vector3: return Vector3(p.x, y, p.z)
static func pick(rand: RandomNumberGenerator) -> float: return -1.0 if rand.randf() < 0.5 else 1.0
