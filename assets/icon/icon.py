"""The app icon, rendered with Blender from the flat art `art.swift` draws:

    swiftc assets/icon/art.swift -o art && ./art ART.png
    blender -b --factory-startup -P assets/icon/icon.py -- ART.png OUT.png [SIZE] [SAMPLES]

A pebble, a circle pulled out of true, half dark grey and half white; "NVS Code" changes
colour where the halves meet. One unit is 100 px of the 1024 px canvas.
"""
import math
import sys

import bpy
from mathutils import Vector

args = sys.argv[sys.argv.index("--") + 1 :]
art, out = args[0], args[1]
size = int(args[2]) if len(args) > 2 else 1024
samples = int(args[3]) if len(args) > 3 else 256

RADIUS = 4.40
STEPS = 720  # points around the outline
EDGE = 0.62  # height of the rounded edge
INSET = 0.075  # how far the edge leans in, as a share of the radius
DOME = 0.20  # rise of the face from the edge to the middle

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


def outline(t):
    """The distorted circle: slow waves on the radius."""
    waves = (0.026, 2, -0.8), (0.020, 3, 0.5), (0.014, 4, 2.2), (0.006, 5, 0.0)
    return RADIUS * (1 + sum(a * math.cos(n * t + p) for a, n, p in waves))


def link(o):
    scene.collection.objects.link(o)
    return o


def stone():
    """Satin stone under a thin clear coat, coloured by the art seen from above."""
    m = bpy.data.materials.new("stone")
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    b = nodes["Principled BSDF"]
    b.inputs["Roughness"].default_value = 0.5
    b.inputs["Coat Weight"].default_value = 0.35
    b.inputs["Coat Roughness"].default_value = 0.12
    noise = nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = 90
    noise.inputs["Detail"].default_value = 4
    bump = nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = 0.10
    bump.inputs["Distance"].default_value = 0.01
    links.new(noise.outputs["Fac"], bump.inputs["Height"])
    links.new(bump.outputs["Normal"], b.inputs["Normal"])
    image = nodes.new("ShaderNodeTexImage")
    image.image = bpy.data.images.load(art)
    image.extension = "EXTEND"
    place = nodes.new("ShaderNodeMapping")
    place.inputs["Location"].default_value = (0.5, 0.5, 0)
    place.inputs["Scale"].default_value = (1 / 10.24, 1 / 10.24, 1)
    links.new(nodes.new("ShaderNodeNewGeometry").outputs["Position"], place.inputs[0])
    links.new(place.outputs[0], image.inputs[0])
    links.new(image.outputs[0], b.inputs["Base Color"])
    return m


def pebble():
    # (share of the radius, height), from the foot over the edge to the middle
    quarter = [math.pi / 2 * i / 24 for i in range(25)]
    profile = [(1, -1.2)]
    profile += [(1 - INSET * (1 - math.cos(a)), EDGE * (math.sin(a) - 1)) for a in quarter]
    profile += [((1 - INSET) * s, DOME * (1 - s * s)) for s in (1 - i / 40 for i in range(1, 40))]
    turn = [2 * math.pi * i / STEPS for i in range(STEPS)]
    verts = [
        (outline(t) * s * math.cos(t), outline(t) * s * math.sin(t), z)
        for s, z in profile
        for t in turn
    ]
    faces = [
        (k + i, k + (i + 1) % STEPS, k + STEPS + (i + 1) % STEPS, k + STEPS + i)
        for k in range(0, STEPS * (len(profile) - 1), STEPS)
        for i in range(STEPS)
    ]
    faces.append(range(STEPS * (len(profile) - 1), STEPS * len(profile)))
    mesh = bpy.data.meshes.new("pebble")
    mesh.from_pydata(verts, [], faces)
    mesh.materials.append(stone())
    for p in mesh.polygons:
        p.use_smooth = True
    link(bpy.data.objects.new("pebble", mesh))


def area(at, sides, power, color=(1, 1, 1)):
    light = bpy.data.lights.new("area", "AREA")
    light.shape, (light.size, light.size_y) = "RECTANGLE", sides
    light.energy, light.color = power, color
    o = link(bpy.data.objects.new("area", light))
    o.location = at
    o.rotation_euler = (-Vector(at)).to_track_quat("-Z", "Y").to_euler()


pebble()
area((-4.5, 7, 8), (5, 3.5), 420, (1, 0.99, 0.97))
area((4, -5, 10), (7, 7), 130)
area((0, 9.5, 2), (9, 1), 220)

world = bpy.data.worlds.new("world")
world.use_nodes = True
world.node_tree.nodes["Background"].inputs["Color"].default_value = (1, 1, 1, 1)
world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0.62
scene.world = world

cam = bpy.data.cameras.new("camera")
cam.type, cam.ortho_scale = "ORTHO", 10.24
camera = link(bpy.data.objects.new("camera", cam))
camera.location = (0, 0, 20)
scene.camera = camera

r = scene.render
r.engine = "CYCLES"
r.resolution_x = r.resolution_y = size
r.film_transparent = True
r.filepath = out
r.image_settings.file_format = "PNG"
r.image_settings.color_mode = "RGBA"
scene.view_settings.view_transform = "Khronos PBR Neutral"
scene.cycles.samples = samples
scene.cycles.use_denoising = True
bpy.ops.render.render(write_still=True)
