# Test-only observer. Run the pinned SceneTree's own assertions and waits.
# Print after the measured interval so terminal I/O cannot extend the sample.
extends "res://verify_world_timing.gd"

var _sample_start := -1
var _world_start := 0.0
var _save_ms := 0
var _first_save_ms := 0
var _last_frame := -1
var _frame_gap := 0
var _longest_gap := 0
var _frames := 0
var _sample := {}
var _sent := false

func _initialize() -> void:
    process_frame.connect(_record_frame)
    super._initialize()

func _record_frame() -> void:
    var tick := Time.get_ticks_msec()
    if _sample_start >= 0 and not _sent:
        _frames += 1
        if _last_frame >= 0:
            _frame_gap = tick - _last_frame
            _longest_gap = maxi(_longest_gap, _frame_gap)
    _last_frame = tick

func checkpoint() -> void:
    var started := Time.get_ticks_msec()
    super.checkpoint()
    _save_ms = Time.get_ticks_msec() - started

func saved(path: String) -> Dictionary:
    var data := super.saved(path)
    if path != simulation_path or _sent or not _sample.is_empty():
        return data
    if _sample_start < 0:
        _first_save_ms = _save_ms
        _world_start = float(data.worldMilliseconds)
        _sample_start = Time.get_ticks_msec()
    else:
        var now := Time.get_ticks_msec()
        _sample = {
            "wall_ms": now - _sample_start,
            "world_delta_ms": float(data.worldMilliseconds) - _world_start,
            "rate": float(data.secondsPerRealSecond),
            "frames": _frames,
            "last_frame_ms": _frame_gap,
            "longest_frame_ms": _longest_gap,
            "first_save_ms": _first_save_ms,
            "second_save_ms": _save_ms
        }
        _emit_sample.call_deferred()
    return data

func _emit_sample() -> void:
    if not _sent and not _sample.is_empty():
        _sent = true
        print("KITHRAIL_CLOCK ", JSON.stringify(_sample))

func fail(reason: String) -> void:
    _emit_sample()
    super.fail(reason)
