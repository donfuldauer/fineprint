# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Draws app/icon.svg in every size and packs the icon files of the three systems:
##   godot --headless --path . --script res://tools/icons.gd

const SOURCE := "res://app/icon.svg"
## Width of the drawing's view box.
const VIEW := 64.0
const WINDOWS: Array[int] = [16, 24, 32, 48, 64, 128, 256]
## Type codes of the ICNS format that hold PNG data, and their widths.
const MAC: Dictionary[String, int] = {
	"icp4": 16, "ic11": 32, "icp5": 32, "ic12": 64, "ic07": 128, "ic13": 256, "ic08": 256,
	"ic14": 512, "ic09": 512, "ic10": 1024,
}
## An icon of macOS leaves a margin: the shape is 824 of 1024 points wide.
const MAC_SHAPE := 824.0 / 1024.0

func _initialize() -> void:
	_save("res://app/icon.png", _png(512))
	_save("res://app/icon.ico", _ico())
	_save("res://app/icon.icns", _icns())
	quit()

func _draw(width: int) -> Image:
	var image := Image.new()
	image.load_svg_from_string(FileAccess.get_file_as_string(SOURCE), width / VIEW)
	image.convert(Image.FORMAT_RGBA8)
	return image

func _png(width: int, shape := 1.0) -> PackedByteArray:
	if shape == 1.0: return _draw(width).save_png_to_buffer()
	var inner := _draw(roundi(width * shape))
	var image := Image.create_empty(width, width, false, Image.FORMAT_RGBA8)
	@warning_ignore("integer_division")
	image.blit_rect(inner, Rect2i(Vector2i.ZERO, inner.get_size()), Vector2i.ONE * ((width - inner.get_width()) / 2))
	return image.save_png_to_buffer()

func _ico() -> PackedByteArray:
	var out := StreamPeerBuffer.new()
	out.put_u16(0)
	out.put_u16(1)
	out.put_u16(WINDOWS.size())
	var offset := 6 + 16 * WINDOWS.size()
	var data := PackedByteArray()
	for width in WINDOWS:
		var png := _png(width)
		# 256 is written as 0.
		out.put_u8(width % 256)
		out.put_u8(width % 256)
		out.put_u16(0)
		out.put_u16(1)
		out.put_u16(32)
		out.put_u32(png.size())
		out.put_u32(offset + data.size())
		data.append_array(png)
	out.put_data(data)
	return out.data_array

func _icns() -> PackedByteArray:
	var data := StreamPeerBuffer.new()
	data.big_endian = true
	for type: String in MAC:
		var png := _png(MAC[type], MAC_SHAPE)
		data.put_data(type.to_ascii_buffer())
		data.put_u32(png.size() + 8)
		data.put_data(png)
	var out := StreamPeerBuffer.new()
	out.big_endian = true
	out.put_data("icns".to_ascii_buffer())
	out.put_u32(data.get_size() + 8)
	out.put_data(data.data_array)
	return out.data_array

func _save(path: String, bytes: PackedByteArray) -> void:
	FileAccess.open(path, FileAccess.WRITE).store_buffer(bytes)
	print("%s: %d kB" % [path, ceili(bytes.size() / 1024.0)])
