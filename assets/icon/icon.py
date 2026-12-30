"""The app icon, rendered with Blender:

    blender -b --factory-startup -P assets/icon/icon.py -- OUT.png [SIZE] [SAMPLES]

The sign is a logical NOT whose downstroke is a lit text cursor. The canvas is Apple's icon
grid, one unit per 100 px: an 824 px tile in 1024 px.
"""
import math
import sys

import bpy

args = sys.argv[sys.argv.index("--") + 1 :]
out = args[0]
size = int(args[1]) if len(args) > 1 else 1024
samples = int(args[2]) if len(args) > 2 else 512

TILE = 4.12  # half the tile
STROKE = 1.0
BAR = 5.0  # the bar's length
DROP = 3.4  # from the bar's top to the cursor's foot
HOT = (1.0, 0.36, 0.035, 1)  # the cursor's face
EMBER = (0.80, 0.09, 0.0, 1)  # its edges
GLOW = 9.0  # what it throws on the tile

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


def material(name, color, roughness, coat=0.0, grain=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    b = nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = color
    b.inputs["Roughness"].default_value = roughness
    b.inputs["Coat Weight"].default_value = coat
    if grain:
        noise = nodes.new("ShaderNodeTexNoise")
        noise.inputs["Scale"].default_value = 60
        bump = nodes.new("ShaderNodeBump")
        bump.inputs["Strength"].default_value = grain
        bump.inputs["Distance"].default_value = 0.01
        links.new(noise.outputs["Fac"], bump.inputs["Height"])
        links.new(bump.outputs["Normal"], b.inputs["Normal"])
    return m


def lamp(name):
    """Lit from inside: hot where it faces the eye, deeper where it turns away."""
    m = material(name, (0.02, 0.005, 0, 1), 0.25, coat=0.6)
    nodes, links = m.node_tree.nodes, m.node_tree.links
    facing = nodes.new("ShaderNodeLayerWeight")
    facing.inputs["Blend"].default_value = 0.45
    mix = nodes.new("ShaderNodeMix")
    mix.data_type = "RGBA"
    mix.inputs[6].default_value, mix.inputs[7].default_value = HOT, EMBER
    links.new(facing.outputs["Facing"], mix.inputs["Factor"])
    b = nodes["Principled BSDF"]
    links.new(mix.outputs[2], b.inputs["Emission Color"])
    # The eye sees a colour, not a white-out; the tile and the bar get the full light.
    path = nodes.new("ShaderNodeLightPath")
    strength = nodes.new("ShaderNodeMix")
    strength.inputs[2].default_value, strength.inputs[3].default_value = GLOW, 0.95
    links.new(path.outputs["Is Camera Ray"], strength.inputs["Factor"])
    links.new(strength.outputs[0], b.inputs["Emission Strength"])
    return m


def solid(name, outline, bottom, top, bevel, mat):
    """`outline` extruded from `bottom` to `top`, its edges rounded."""
    n = len(outline)
    verts = [(x, y, z) for z in (bottom, top) for x, y in outline]
    faces = [list(range(n))[::-1], list(range(n, 2 * n))]
    faces += [[i, (i + 1) % n, n + (i + 1) % n, n + i] for i in range(n)]
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(verts, [], faces)
    mesh.materials.append(mat)
    o = bpy.data.objects.new(name, mesh)
    scene.collection.objects.link(o)
    mod = o.modifiers.new("bevel", "BEVEL")
    mod.width, mod.segments = bevel, 10
    mod.limit_method, mod.angle_limit = "ANGLE", math.radians(40)
    for p in mesh.polygons:
        p.use_smooth = True
    o.modifiers.new("normals", "WEIGHTED_NORMAL").keep_sharp = False
    return o


def rounded(x0, y0, x1, y1, r, steps=16):
    pts = []
    for cx, cy, a in ((x1 - r, y1 - r, 0), (x0 + r, y1 - r, 90), (x0 + r, y0 + r, 180), (x1 - r, y0 + r, 270)):
        for i in range(steps + 1):
            t = math.radians(a + 90 * i / steps)
            pts.append((cx + r * math.cos(t), cy + r * math.sin(t)))
    return pts


def squircle(half, n=5.0, steps=256):
    def p(v):
        return math.copysign(abs(v) ** (2 / n), v)

    ts = [2 * math.pi * i / steps for i in range(steps)]
    return [(half * p(math.cos(t)), half * p(math.sin(t))) for t in ts]


def area(name, at, size, power, color=(1, 1, 1)):
    light = bpy.data.lights.new(name, "AREA")
    light.shape, light.size, light.size_y = "RECTANGLE", *size
    light.energy, light.color = power, color
    o = bpy.data.objects.new(name, light)
    o.location = at
    target = bpy.data.objects["aim"]
    c = o.constraints.new("TRACK_TO")
    c.target, c.track_axis, c.up_axis = target, "TRACK_NEGATIVE_Z", "UP_Y"
    scene.collection.objects.link(o)


scene.collection.objects.link(bpy.data.objects.new("aim", None))

graphite = material("graphite", (0.022, 0.024, 0.029, 1), 0.42, grain=0.25)
ceramic = material("ceramic", (0.80, 0.78, 0.74, 1), 0.38, coat=0.35)

solid("tile", squircle(TILE), -0.9, 0, 0.11, graphite)
# A little left of centre: the cursor weighs on the right.
left, right, top = -BAR / 2 - 0.12, BAR / 2 - 0.12, DROP / 2
solid("bar", rounded(left, top - STROKE, right, top, 0.16), 0, 0.62, 0.13, ceramic)
solid("cursor", rounded(right - STROKE, top - DROP, right, top - STROKE - 0.06, 0.16), 0.02, 0.5, 0.15, lamp("lit"))

area("key", (-3.5, 7.5, 8), (7, 4), 900, (1, 0.98, 0.95))
area("fill", (6, -5, 9), (6, 6), 120, (0.75, 0.85, 1))
area("rim", (0, 9, 1.6), (9, 0.8), 260)

cam = bpy.data.cameras.new("camera")
cam.type, cam.ortho_scale = "ORTHO", 10.24
camera = bpy.data.objects.new("camera", cam)
camera.location = (0, 0, 20)
scene.collection.objects.link(camera)
scene.camera = camera

world = bpy.data.worlds.new("world")
world.use_nodes = True
world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.05, 0.055, 0.065, 1)
scene.world = world

r = scene.render
r.engine = "CYCLES"
r.resolution_x = r.resolution_y = size
r.film_transparent = True
r.filepath = out
r.image_settings.file_format = "PNG"
r.image_settings.color_mode = "RGBA"
scene.view_settings.view_transform = "Standard"
scene.cycles.samples = samples
scene.cycles.use_denoising = True
bpy.ops.render.render(write_still=True)
