# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name StagePost
extends CompositorEffect
## Ambient occlusion, bloom and color grade of the web version, in linear HDR before tone mapping.
## Bloom is a port of UnrealBloomPass, because Godot's glow has another shape and another curve.
## Stage feeds the values from the mood. In the editor they can be changed here to try things.

const SHADERS := {
	&"occlude": preload("occlude.glsl"), &"bright": preload("bright.glsl"),
	&"blur": preload("blur.glsl"), &"finish": preload("finish.glsl"),
}
const KERNELS: Array[int] = [6, 10, 14, 18, 22]
const CONTEXT := &"stage_post"

@export_group("Ambient occlusion")
@export var occlusion := false
@export_range(0, 1) var occlusion_amount := 0.85
@export_group("Bloom")
@export var bloom := true
@export_range(0, 2) var bloom_strength := 0.45
@export_range(0, 1) var bloom_radius := 0.6
@export_range(0, 4) var bloom_threshold := 1.0
@export_group("Grade")
## Linear RGB, like all colors here.
@export var lift := Color.BLACK
@export var gain := Color.WHITE
@export_range(0, 2) var saturation := 1.0
@export_range(0, 1) var vignette := 0.3
@export_group("Moment")
@export_range(0, 1) var flash := 0.0
@export var flash_color := Color.WHITE
@export var time := 0.0

var _device: RenderingDevice
var _programs: Dictionary[StringName, RID]
var _pipelines: Dictionary[StringName, RID]
var _sampler: RID
var _taps: Array[PackedFloat32Array] = []

func _init() -> void:
	effect_callback_type = EFFECT_CALLBACK_TYPE_POST_TRANSPARENT
	access_resolved_color = true
	access_resolved_depth = true
	for radius in KERNELS: _taps.append(_kernel(radius))
	RenderingServer.call_on_render_thread(_build)

func _notification(what: int) -> void:
	if what != NOTIFICATION_PREDELETE or _device == null: return
	# Pipelines go with their shaders.
	for program: RID in _programs.values(): _device.free_rid(program)
	if _sampler.is_valid(): _device.free_rid(_sampler)

func _build() -> void:
	# There is none without a display, or with the Compatibility renderer.
	_device = RenderingServer.get_rendering_device()
	if _device == null: return
	for key: StringName in SHADERS:
		var file: RDShaderFile = SHADERS[key]
		var program := _device.shader_create_from_spirv(file.get_spirv())
		if not program.is_valid(): continue
		_programs[key] = program
		_pipelines[key] = _device.compute_pipeline_create(program)
	var state := RDSamplerState.new()
	state.min_filter = RenderingDevice.SAMPLER_FILTER_LINEAR
	state.mag_filter = RenderingDevice.SAMPLER_FILTER_LINEAR
	_sampler = _device.sampler_create(state)

## Center weight, number of pairs, then offset and weight of 11 pairs of samples.
func _kernel(radius: int) -> PackedFloat32Array:
	var sigma := radius / 3.0
	var weights: Array[float] = []
	for i in radius + 1:
		weights.append(0.39894 * exp(-0.5 * i * i / (sigma * sigma)) / sigma if i < radius else 0.0)
	var taps := PackedFloat32Array()
	for i in range(1, radius, 2):
		var sum := weights[i] + weights[i + 1]
		taps.append((i * weights[i] + (i + 1) * weights[i + 1]) / sum)
		taps.append(sum)
	var head := PackedFloat32Array([weights[0], 0.0])
	head.append_array(taps)
	head.resize(24)
	return head

func _render_callback(_type: int, data: RenderData) -> void:
	if _device == null or _pipelines.size() < SHADERS.size(): return
	var buffers := data.get_render_scene_buffers() as RenderSceneBuffersRD
	var scene := data.get_render_scene_data() as RenderSceneDataRD
	if buffers == null or scene == null: return
	var size := buffers.get_internal_size()
	if size.x < 32 or size.y < 32: return
	for view in buffers.get_view_count():
		var color := buffers.get_color_layer(view)
		var copy := _texture(buffers, "picture%d" % view, size)
		_occlude(color, buffers.get_depth_layer(view), copy, size, scene.get_view_projection(view))
		var glow: Array[RID] = []
		if bloom and bloom_strength > 0.0: glow = _bloom(buffers, copy, size, view)
		_finish(copy, color, glow, size)

func _occlude(color: RID, depth: RID, copy: RID, size: Vector2i, lens: Projection) -> void:
	var push := PackedFloat32Array([lens.x.x, lens.y.y, lens.z.z, lens.w.z]).to_byte_array()
	push.append_array(PackedInt32Array([size.x, size.y]).to_byte_array())
	push.append_array(PackedFloat32Array([occlusion_amount if occlusion else 0.0, 0.0]).to_byte_array())
	_run(&"occlude", [_sampled(0, [color]), _sampled(1, [depth]), _written(2, copy)], push, size)

func _bloom(buffers: RenderSceneBuffersRD, picture: RID, full: Vector2i, view: int) -> Array[RID]:
	var size := _half(full)
	var source := _texture(buffers, "bright%d" % view, size)
	var push := PackedInt32Array([size.x, size.y]).to_byte_array()
	push.append_array(PackedFloat32Array([bloom_threshold, 0.0]).to_byte_array())
	_run(&"bright", [_sampled(0, [picture]), _written(1, source)], push, size)
	var result: Array[RID] = []
	for i in KERNELS.size():
		var across := _texture(buffers, "across%d_%d" % [view, i], size)
		var down := _texture(buffers, "down%d_%d" % [view, i], size)
		_blur(source, across, size, Vector2.RIGHT, _taps[i], KERNELS[i])
		_blur(across, down, size, Vector2.DOWN, _taps[i], KERNELS[i])
		result.append(down)
		source = down
		size = _half(size)
	return result

func _blur(from: RID, to: RID, size: Vector2i, direction: Vector2, taps: PackedFloat32Array, radius: int) -> void:
	var push := PackedInt32Array([size.x, size.y]).to_byte_array()
	push.append_array(PackedFloat32Array([direction.x, direction.y]).to_byte_array())
	var at := push.size() + 4
	push.append_array(taps.to_byte_array())
	push.encode_s32(at, radius >> 1)
	_run(&"blur", [_sampled(0, [from]), _written(1, to)], push, size)

func _finish(copy: RID, color: RID, glow: Array[RID], size: Vector2i) -> void:
	var push := PackedFloat32Array([
		lift.r, lift.g, lift.b, saturation, gain.r, gain.g, gain.b, vignette,
		flash_color.r, flash_color.g, flash_color.b, flash,
	]).to_byte_array()
	push.append_array(PackedInt32Array([size.x, size.y]).to_byte_array())
	push.append_array(PackedFloat32Array([
		0.0 if glow.is_empty() else bloom_strength, bloom_radius, fmod(time, 1.0), 0.0, 0.0, 0.0,
	]).to_byte_array())
	# The shader wants five pictures, even if it won't look at them.
	var layers := glow.duplicate()
	while layers.size() < KERNELS.size(): layers.append(copy)
	_run(&"finish", [_sampled(0, [copy]), _written(1, color), _sampled(2, layers)], push, size)

func _run(key: StringName, uniforms: Array[RDUniform], push: PackedByteArray, size: Vector2i) -> void:
	var bound := UniformSetCacheRD.get_cache(_programs[key], 0, uniforms)
	var list := _device.compute_list_begin()
	_device.compute_list_bind_compute_pipeline(list, _pipelines[key])
	_device.compute_list_bind_uniform_set(list, bound, 0)
	_device.compute_list_set_push_constant(list, push, push.size())
	_device.compute_list_dispatch(list, ceili(size.x / 8.0), ceili(size.y / 8.0), 1)
	_device.compute_list_end()

## Kept by the viewport, which also drops it when its size changes.
func _texture(buffers: RenderSceneBuffersRD, key: String, size: Vector2i) -> RID:
	if buffers.has_texture(CONTEXT, key): return buffers.get_texture(CONTEXT, key)
	return buffers.create_texture(CONTEXT, key, RenderingDevice.DATA_FORMAT_R16G16B16A16_SFLOAT,
		RenderingDevice.TEXTURE_USAGE_SAMPLING_BIT | RenderingDevice.TEXTURE_USAGE_STORAGE_BIT,
		RenderingDevice.TEXTURE_SAMPLES_1, size, 1, 1, true, false)

func _sampled(binding: int, textures: Array[RID]) -> RDUniform:
	var uniform := RDUniform.new()
	uniform.uniform_type = RenderingDevice.UNIFORM_TYPE_SAMPLER_WITH_TEXTURE
	uniform.binding = binding
	for texture in textures:
		uniform.add_id(_sampler)
		uniform.add_id(texture)
	return uniform

func _written(binding: int, texture: RID) -> RDUniform:
	var uniform := RDUniform.new()
	uniform.uniform_type = RenderingDevice.UNIFORM_TYPE_IMAGE
	uniform.binding = binding
	uniform.add_id(texture)
	return uniform

## Halves and rounds like the web version.
func _half(size: Vector2i) -> Vector2i:
	return Vector2i(maxi(1, (size.x + 1) >> 1), maxi(1, (size.y + 1) >> 1))
