# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PrintedTexture
extends Texture2DRD
## A picture that stays on the graphics card, with mipmaps. Made from a viewport, which has none, or
## from an imported picture without them.

const GROUP := 8

static var _shader := RID()
static var _pipeline := RID()
static var _sampler := RID()

var _texture := RID()

## Fires when viewports have been drawn. A headless run draws nothing, so there it is the next frame.
static func drawn() -> Signal:
	return (Engine.get_main_loop() as SceneTree).process_frame if DisplayServer.get_name() == "headless" else RenderingServer.frame_post_draw

## Copies a picture. `color` is set for pictures that are read as sRGB colors: they are averaged as light.
static func copy(source: Texture2D, color := false) -> Texture2D:
	if DisplayServer.get_name() == "headless" and source is ViewportTexture:
		# Nothing was drawn. Tests still get a texture of the right size.
		var blank := PlaceholderTexture2D.new()
		blank.size = source.get_size()
		return blank
	if RenderingServer.get_rendering_device() == null:
		# Without a rendering device, as in a headless run or with the Compatibility renderer.
		var image := source.get_image()
		if image == null or image.is_empty(): return source
		if image.is_compressed(): image.decompress()
		image.generate_mipmaps()
		return ImageTexture.create_from_image(image)
	var made := PrintedTexture.new()
	RenderingServer.call_on_render_thread(made._fill.bind(source, source.get_rid(), source.get_size(), color))
	return made

## Gives back what all copies share.
static func close() -> void:
	var device := RenderingServer.get_rendering_device()
	if device == null or not _pipeline.is_valid(): return
	for rid: RID in [_pipeline, _shader, _sampler]: device.free_rid(rid)
	_pipeline = RID()

func _fill(_keep: Texture2D, source: RID, size: Vector2i, color: bool) -> void:
	var device := RenderingServer.get_rendering_device()
	if not _pipeline.is_valid():
		_shader = device.shader_create_from_spirv((load("res://cards/shaders/mipmaps.glsl") as RDShaderFile).get_spirv())
		_pipeline = device.compute_pipeline_create(_shader)
		var state := RDSamplerState.new()
		state.min_filter = RenderingDevice.SAMPLER_FILTER_LINEAR
		state.mag_filter = RenderingDevice.SAMPLER_FILTER_LINEAR
		_sampler = device.sampler_create(state)
	var format := RDTextureFormat.new()
	format.width = size.x
	format.height = size.y
	format.mipmaps = floori(log(maxi(size.x, size.y)) / log(2)) + 1
	format.format = RenderingDevice.DATA_FORMAT_R8G8B8A8_UNORM
	format.usage_bits = RenderingDevice.TEXTURE_USAGE_SAMPLING_BIT | RenderingDevice.TEXTURE_USAGE_STORAGE_BIT | RenderingDevice.TEXTURE_USAGE_CAN_COPY_FROM_BIT
	format.add_shareable_format(RenderingDevice.DATA_FORMAT_R8G8B8A8_UNORM)
	format.add_shareable_format(RenderingDevice.DATA_FORMAT_R8G8B8A8_SRGB)
	_texture = device.texture_create(format, RDTextureView.new())
	var from := RenderingServer.texture_get_rd_texture(source)
	var sets: Array[RID] = []
	var views: Array[RID] = []
	var list := device.compute_list_begin()
	device.compute_list_bind_compute_pipeline(list, _pipeline)
	for level in format.mipmaps:
		var view := device.texture_create_shared_from_slice(RDTextureView.new(), _texture, 0, level)
		var before := RDUniform.new()
		before.uniform_type = RenderingDevice.UNIFORM_TYPE_SAMPLER_WITH_TEXTURE
		before.binding = 0
		before.add_id(_sampler)
		before.add_id(from)
		var after := RDUniform.new()
		after.uniform_type = RenderingDevice.UNIFORM_TYPE_IMAGE
		after.binding = 1
		after.add_id(view)
		var both := device.uniform_set_create([before, after], _shader, 0)
		var wide := Vector2i(maxi(1, size.x >> level), maxi(1, size.y >> level))
		device.compute_list_bind_uniform_set(list, both, 0)
		var push := PackedInt32Array([wide.x, wide.y, 1 if color and level > 0 else 0, 0]).to_byte_array()
		device.compute_list_set_push_constant(list, push, push.size())
		device.compute_list_dispatch(list, ceili(float(wide.x) / GROUP), ceili(float(wide.y) / GROUP), 1)
		device.compute_list_add_barrier(list)
		sets.append(both)
		views.append(view)
		from = view
	device.compute_list_end()
	for rid in sets: device.free_rid(rid)
	for rid in views: device.free_rid(rid)
	texture_rd_rid = _texture

func _notification(what: int) -> void:
	if what == NOTIFICATION_PREDELETE and _texture.is_valid():
		texture_rd_rid = RID()
		RenderingServer.call_on_render_thread(RenderingServer.get_rendering_device().free_rid.bind(_texture))
