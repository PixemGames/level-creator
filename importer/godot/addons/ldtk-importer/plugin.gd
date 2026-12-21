@tool
extends EditorPlugin

var ldtk_plugin
var config = ConfigFile.new()

func _enter_tree() -> void:
	var engine := Engine.get_version_info()
	if engine.major != 4 or engine.minor != 8 or engine.patch != 0 or engine.status != "stable":
		push_error("LDtk importer requires Godot 4.8 stable. Found " + engine.string)
		return
	ldtk_plugin = preload("ldtk-importer.gd").new()
	add_import_plugin(ldtk_plugin)

	var config = ConfigFile.new()
	var err = config.load("res://addons/ldtk-importer/plugin.cfg")
	var version = config.get_value("plugin", "version", "0.0")

	print_rich("[color=#ffcc00]█ Godot-LDtk-Importer █[/color] %s | [url=https://gleeson.dev]@gleeson.dev[/url] | [url=https://github.com/heygleeson/godot-ldtk-importer]View on Github[/url]" % [version])

func _exit_tree() -> void:
	if ldtk_plugin:
		remove_import_plugin(ldtk_plugin)
		ldtk_plugin = null
