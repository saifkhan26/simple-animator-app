"""Animator Link: lets the Animator app take this Blender's camera view and
perspective.

Install once (Edit > Preferences > Add-ons > Install from Disk) and tick it.
From then on Blender connects to Animator by itself whenever both are open;
the status bar says "Animator: linked". It finds Animator on whatever port
Animator listens on: Animator writes it to a file in its config folder, read
before each try. Everything starts in Animator's File > Blender menu.
Blender only answers:

* the scene camera on Animator's frames, for its perspective grid;
* the camera's view on those frames, drawn the way the 3D Viewport shows it,
  for a background layer: its shading, and its overlays when they are on
  (the Overlays toggle and what it shows decide). It keeps the camera frame's own
  shape (the scene's resolution and pixel aspect): Animator says how big a
  box it has, and the frame is drawn as large as fits in it, never cut.

Animator's frames are matched to this scene's by time, from the scene's start
frame, so different frame rates line up. Those two change nothing in the .blend:
the frame is put back after each answer.

One thing does change it, when asked for in Animator: "Send perspective to
Blender" makes or updates a camera of its own, "Animator camera", and looks
through it. Other cameras are left alone, the render size changes only when its
shape isn't Animator's, and one undo takes it all back.

The wire format is in Animator's src/blender_link.rs: a little-endian u32
header length, a JSON header, then the header's "bytes" of payload.
"""

bl_info = {
    "name": "Animator Link",
    "author": "Animator",
    "version": (2, 2, 0),
    "blender": (4, 2, 0),
    "location": "Status bar; Animator's File > Blender menu",
    "description": "Lets the Animator app take this Blender's camera view and perspective, and send its own",
    "category": "Interface",
}

import hashlib
import json
import math
import os
import queue
import socket
import sys
import threading

import bpy
import gpu
import numpy as np
from bpy.app.handlers import persistent
from mathutils import Matrix

PROTO = 2
# What this add-on can do besides the protocol's first requests.
CAN = ["set_camera"]
# The camera Animator sends: its name, and the property it is found again by
# however it is renamed.
CAMERA_NAME = "Animator camera"
CAMERA_MARK = "animator_link_camera"
DEFAULT_PORT = 47811
# Where Animator writes the port it listens on, in its config folder.
PORT_FILE = "blender-link-port"
# Overrides the port file: for tests, which run their own Animator side.
ENV_PORT = "ANIMATOR_LINK_PORT"
MAX_HEADER = 16 << 20
MAX_SIDE = 16384
# How often the main thread looks for requests while nothing is running.
IDLE = 0.1


# --- Wire format --------------------------------------------------------------


def encode(header, payload_len=0):
    h = dict(header)
    h["bytes"] = payload_len
    j = json.dumps(h, separators=(",", ":")).encode("utf-8")
    return len(j).to_bytes(4, "little") + j


def recv_exact(s, n):
    buf = bytearray(n)
    view = memoryview(buf)
    got = 0
    while got < n:
        k = s.recv_into(view[got:], n - got)
        if k == 0:
            raise ConnectionError("Animator closed the connection")
        got += k
    return bytes(buf)


def read_message(s):
    n = int.from_bytes(recv_exact(s, 4), "little")
    if n <= 0 or n > MAX_HEADER:
        raise ConnectionError("bad header length %d" % n)
    header = json.loads(recv_exact(s, n).decode("utf-8"))
    extra = int(header.get("bytes", 0) or 0)
    if extra:
        # Nothing Animator sends carries a payload yet.
        recv_exact(s, extra)
    return header


# --- The connection, on threads of its own (never touches bpy) ---------------


def port_file():
    """Animator's port file: in its config folder, as the dirs crate has it."""
    if sys.platform == "win32":
        base = os.environ.get("APPDATA")
    elif sys.platform == "darwin":
        base = os.path.expanduser("~/Library/Application Support")
    else:
        base = os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config")
    return os.path.join(base, "animator-app", PORT_FILE) if base else None


def animator_port():
    """The port to try now: ANIMATOR_LINK_PORT, else the one Animator wrote,
    else the default. Read again before every try, so an Animator started
    later, or on another port, is found."""
    env = os.environ.get(ENV_PORT)
    if env:
        try:
            return int(env)
        except ValueError:
            pass
    path = port_file()
    if path:
        try:
            with open(path, encoding="ascii") as f:
                p = int(f.read().strip())
            if 0 < p < 65536:
                return p
        except (OSError, ValueError):
            pass
    return DEFAULT_PORT


class Net:
    def __init__(self):
        self.inbox = queue.Queue()
        # A few frames at most wait to be sent, so a slow reader can't make
        # Blender hold a whole shot in memory.
        self.outbox = queue.Queue(maxsize=3)
        self.stop = threading.Event()
        self.lock = threading.Lock()
        self.sock = None
        self.connected = False
        self.reader = threading.Thread(target=self._run, name="animator-link", daemon=True)
        self.writer = threading.Thread(target=self._send_loop, name="animator-link-send", daemon=True)

    def start(self):
        self.reader.start()
        self.writer.start()

    def close(self):
        self.stop.set()
        with self.lock:
            s = self.sock
        if s is not None:
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
        self.drain()
        try:
            self.outbox.put_nowait(None)
        except queue.Full:
            pass

    def drain(self):
        while True:
            try:
                self.outbox.get_nowait()
            except queue.Empty:
                return

    def _run(self):
        while not self.stop.is_set():
            try:
                s = socket.create_connection(("127.0.0.1", animator_port()), timeout=2.0)
            except OSError:
                self.stop.wait(2.0)
                continue
            try:
                s.settimeout(None)
                s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                s.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 8 << 20)
            except OSError:
                pass
            with self.lock:
                self.sock = s
            self.connected = True
            self.inbox.put({"type": "_connected"})
            try:
                while not self.stop.is_set():
                    self.inbox.put(read_message(s))
            except (OSError, ConnectionError, ValueError):
                pass
            finally:
                with self.lock:
                    if self.sock is s:
                        self.sock = None
                self.connected = False
                try:
                    s.close()
                except OSError:
                    pass
                self.inbox.put({"type": "_disconnected"})
            self.stop.wait(1.0)

    def send(self, header, payload=None, timeout=10.0):
        """Queue a message. False with no Animator, or one that stopped reading."""
        if not self.connected:
            return False
        data = encode(header, len(payload) if payload is not None else 0)
        try:
            self.outbox.put((data, payload), timeout=timeout)
            return True
        except queue.Full:
            return False

    def _send_loop(self):
        while not self.stop.is_set():
            item = self.outbox.get()
            if item is None:
                continue
            data, payload = item
            with self.lock:
                s = self.sock
            if s is None:
                continue
            try:
                s.sendall(data)
                if payload is not None:
                    s.sendall(payload)
            except OSError:
                try:
                    s.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass


# --- The main thread: requests in, answers out --------------------------------


class State:
    net = None
    job = None
    job_id = None
    animator_proto = None


state = State()


def start_net():
    stop_net()
    state.net = Net()
    state.net.start()


def stop_net():
    end_job()
    if state.net is not None:
        state.net.close()
        state.net = None
    state.animator_proto = None


def end_job():
    if state.job is not None:
        # Runs the job's `finally`: the frame goes back.
        state.job.close()
    state.job = None
    state.job_id = None


def file_name():
    return os.path.basename(bpy.data.filepath) or "unsaved"


def redraw():
    wm = bpy.context.window_manager
    if wm is None:
        return
    for win in wm.windows:
        for area in win.screen.areas:
            area.tag_redraw()


def fail(rid, msg):
    if state.net is not None:
        state.net.send({"type": "error", "id": rid, "msg": msg})


def handle(msg):
    kind = msg.get("type")
    net = state.net
    if kind == "_connected":
        net.send({"type": "hello", "proto": PROTO, "blender": bpy.app.version_string, "file": file_name(),
                  "can": CAN})
        redraw()
    elif kind == "_disconnected":
        end_job()
        net.drain()
        state.animator_proto = None
        redraw()
    elif kind == "hello":
        state.animator_proto = msg.get("proto")
        redraw()
    elif kind in ("camera", "grab", "set_camera"):
        end_job()
        if state.animator_proto != PROTO:
            fail(msg.get("id"), "Animator and this add-on speak different versions: save the add-on "
                                "from Animator again and reinstall it.")
            return
        state.job_id = msg.get("id")
        state.job = {"camera": camera_job, "grab": grab_job, "set_camera": set_camera_job}[kind](msg)
        redraw()
    elif kind == "cancel":
        if state.job is not None and state.job_id == msg.get("id"):
            end_job()
            redraw()


def tick():
    net = state.net
    if net is None:
        return 1.0
    while True:
        try:
            msg = net.inbox.get_nowait()
        except queue.Empty:
            break
        try:
            handle(msg)
        except Exception as e:  # keep the link alive whatever one request does
            print("Animator Link:", repr(e))
            fail(msg.get("id"), "Blender couldn't answer: %s" % e)
    if state.job is None:
        return IDLE
    try:
        return next(state.job)
    except StopIteration:
        pass
    except Exception as e:
        print("Animator Link:", repr(e))
        fail(state.job_id, "Blender couldn't answer: %s" % e)
    state.job = None
    state.job_id = None
    redraw()
    return IDLE


# --- Answers --------------------------------------------------------------------


def scene_frame(scene, i, fps):
    """Animator's frame `i`, at `fps`, as this scene's frame and subframe."""
    bfps = scene.render.fps / (scene.render.fps_base or 1.0)
    f = scene.frame_start + i * bfps / float(fps)
    whole = math.floor(f + 1e-6)
    sub = f - whole
    if sub < 1e-4:
        sub = 0.0
    return int(whole), sub


def flat(m):
    return [float(v) for row in m for v in row]


def animated(idb):
    ad = getattr(idb, "animation_data", None)
    return bool(ad and (ad.action or len(ad.drivers) or len(ad.nla_tracks)))


def is_still(cam):
    """Nothing can move the camera: no animation, drivers or constraints on it
    or anything it hangs from, and none on its lens."""
    o = cam
    while o is not None:
        if animated(o) or len(o.constraints):
            return False
        o = o.parent
    return not animated(cam.data)


def find_view3d():
    """The biggest 3D Viewport open: its window, area, space and region."""
    best = None
    for win in bpy.context.window_manager.windows:
        for area in win.screen.areas:
            if area.type != 'VIEW_3D':
                continue
            region = next((r for r in area.regions if r.type == 'WINDOW'), None)
            if region is None:
                continue
            size = area.width * area.height
            if best is None or size > best[0]:
                best = (size, win, area, area.spaces.active, region)
    return best[1:] if best else None


def scene_camera(rid, scene):
    cam = scene.camera
    if cam is None or cam.type != 'CAMERA':
        fail(rid, "Blender's scene has no active camera.")
        return None
    return cam


def frame_size(rid, req):
    w, h = int(req.get("w", 0)), int(req.get("h", 0))
    if not (0 < w <= MAX_SIDE and 0 < h <= MAX_SIDE):
        fail(rid, "Animator asked for a %dx%d frame." % (w, h))
        return None
    return w, h


def camera_shape(scene):
    """The camera frame's width and height as it renders: resolution times
    pixel aspect (the resolution's percentage doesn't change the shape)."""
    r = scene.render
    return r.resolution_x * r.pixel_aspect_x, r.resolution_y * r.pixel_aspect_y


def fit_inside(shape, w, h):
    """The biggest whole-pixel size with the camera frame's shape that fits in
    `w` x `h`."""
    sw, sh = shape
    if sw <= 0 or sh <= 0:
        return w, h
    k = min(w / sw, h / sh)
    return max(1, min(w, round(sw * k))), max(1, min(h, round(sh * k)))


def camera_job(req):
    rid = req.get("id")
    found = find_view3d()
    win = found[0] if found else bpy.context.window_manager.windows[0]
    scene = win.scene
    cam = scene_camera(rid, scene)
    if cam is None:
        return
    r = scene.render
    fps = float(req.get("fps") or 24.0)
    frames = list(req.get("frames") or [0])
    still = is_still(cam)
    if still:
        frames = frames[:1]
    saved = (scene.frame_current, scene.frame_subframe)
    out = []
    try:
        for n, i in enumerate(frames):
            f, sub = scene_frame(scene, i, fps)
            scene.frame_set(f, subframe=sub)
            with bpy.context.temp_override(window=win):
                dg = bpy.context.evaluated_depsgraph_get()
            ce = cam.evaluated_get(dg)
            world = ce.matrix_world.copy()
            # For the frame's own shape: Animator fits it inside its own.
            proj = ce.calc_matrix_camera(
                dg, x=r.resolution_x, y=r.resolution_y, scale_x=r.pixel_aspect_x, scale_y=r.pixel_aspect_y)
            out.append({"i": int(i), "world": flat(world), "view": flat(world.inverted()), "proj": flat(proj)})
            if n % 16 == 15:
                yield 0.0
    finally:
        scene.frame_set(saved[0], subframe=saved[1])
    state.net.send({
        "type": "camera",
        "id": rid,
        "still": still,
        "frames": out,
        "cursor": [float(v) for v in scene.cursor.location],
        "shape": [float(v) for v in camera_shape(scene)],
    })


def draw(found, scene, cam, off, w, h):
    win, area, space, region = found
    rv3d = region.data
    # Looking through the camera, the viewport would draw the camera's own
    # frame on the grab's edges. For the length of the draw it isn't: the
    # viewport only redraws after this returns, so it never shows.
    through = rv3d.view_perspective == 'CAMERA'
    if through:
        rv3d.view_perspective = 'PERSP'
    try:
        with bpy.context.temp_override(window=win, area=area, region=region):
            dg = bpy.context.evaluated_depsgraph_get()
            ce = cam.evaluated_get(dg)
            off.draw_view3d(
                scene, win.view_layer, space, region,
                ce.matrix_world.inverted(), ce.calc_matrix_camera(dg, x=w, y=h),
                do_color_management=True,
            )
    finally:
        if through:
            rv3d.view_perspective = 'CAMERA'


def digest(off):
    return hashlib.blake2b(np.frombuffer(off.texture_color.read(), dtype=np.uint8), digest_size=16).digest()


def compiling():
    try:
        return bpy.app.is_job_running('SHADER_COMPILATION')
    except (TypeError, ValueError):
        return False


def grab_job(req):
    rid = req.get("id")
    found = find_view3d()
    if found is None:
        fail(rid, "Open a 3D Viewport in Blender: the grab is drawn the way it shades.")
        return
    win, area, space, region = found
    scene = win.scene
    cam = scene_camera(rid, scene)
    size = frame_size(rid, req)
    if cam is None or size is None:
        return
    if space.shading.type == 'RENDERED' and scene.render.engine == 'CYCLES':
        fail(rid, "Cycles' Rendered view can't be grabbed. Switch the 3D Viewport to Solid or "
                  "Material Preview, or the render engine to EEVEE.")
        return
    # The camera frame's own shape, as large as fits in the box asked for.
    w, h = fit_inside(camera_shape(scene), *size)
    fps = float(req.get("fps") or 24.0)
    frames = list(req.get("frames") or [0])
    saved = (scene.frame_current, scene.frame_subframe)
    # Material Preview and Rendered draw unfinished while shaders compile.
    settle = space.shading.type in ('MATERIAL', 'RENDERED')
    off = gpu.types.GPUOffScreen(w, h)
    try:
        for n, i in enumerate(frames):
            f, sub = scene_frame(scene, i, fps)
            scene.frame_set(f, subframe=sub)
            draw(found, scene, cam, off, w, h)
            if settle and n == 0:
                # Until two draws in a row agree, a few seconds at most.
                prev = digest(off)
                for _ in range(100):
                    yield 0.05
                    draw(found, scene, cam, off, w, h)
                    cur = digest(off)
                    if cur == prev:
                        break
                    prev = cur
            elif settle:
                waited = 0
                while compiling() and waited < 100:
                    yield 0.05
                    waited += 1
                    draw(found, scene, cam, off, w, h)
            # Rows come bottom-up, as the GPU reads them; Animator flips them.
            pixels = np.frombuffer(off.texture_color.read(), dtype=np.uint8)
            if not state.net.send({"type": "frame", "id": rid, "i": int(i), "w": w, "h": h}, pixels):
                return
            yield 0.0
        state.net.send({"type": "done", "id": rid})
    finally:
        scene.frame_set(saved[0], subframe=saved[1])
        off.free()


def animator_camera(scene):
    """The camera Animator sends to, made the first time."""
    for o in scene.objects:
        if o.type == 'CAMERA' and o.get(CAMERA_MARK):
            return o
    cam = bpy.data.objects.new(CAMERA_NAME, bpy.data.cameras.new(CAMERA_NAME))
    cam[CAMERA_MARK] = True
    scene.collection.objects.link(cam)
    return cam


def set_camera_job(req):
    rid = req.get("id")
    frames = list(req.get("frames") or [])
    if not frames:
        fail(rid, "Animator sent no camera.")
        return
    found = find_view3d()
    win = found[0] if found else bpy.context.window_manager.windows[0]
    scene = win.scene
    fps = float(req.get("fps") or 24.0)
    cam = animator_camera(scene)
    data = cam.data
    cam.animation_data_clear()
    data.animation_data_clear()
    cam.constraints.clear()
    cam.parent = None
    cam.rotation_mode = 'QUATERNION'
    cam.scale = (1.0, 1.0, 1.0)
    data.type = 'PERSP'
    data.sensor_fit = 'HORIZONTAL'
    data.sensor_width = 36.0
    w, h = int(req.get("w") or 0), int(req.get("h") or 0)
    sw, sh = camera_shape(scene)
    if w > 0 and h > 0 and abs(sw * h - sh * w) > 1e-4 * sw * h:
        r = scene.render
        r.resolution_x, r.resolution_y = w, h
        r.pixel_aspect_x = r.pixel_aspect_y = 1.0
    cursor = scene.cursor.location.copy()
    last = None
    for n, c in enumerate(frames):
        m = c["world"]
        loc, rot, _ = Matrix([m[k:k + 4] for k in range(0, 16, 4)]).decompose()
        if last is not None and last.dot(rot) < 0.0:
            # The same turn the near way round, or it spins between keys.
            rot.negate()
        last = rot
        cam.location = loc + cursor
        cam.rotation_quaternion = rot
        data.lens = c["lens"]
        data.shift_x, data.shift_y = c["shift"]
        if len(frames) > 1:
            whole, sub = scene_frame(scene, c["i"], fps)
            for path in ("location", "rotation_quaternion"):
                cam.keyframe_insert(path, frame=whole + sub)
            for path in ("lens", "shift_x", "shift_y"):
                data.keyframe_insert(path, frame=whole + sub)
        if n % 64 == 63:
            yield 0.0
    # The floor from as far as the camera is, and well past it.
    data.clip_end = max(data.clip_end, 20.0 * (cam.location - cursor).length)
    scene.camera = cam
    scene.frame_set(scene.frame_current, subframe=scene.frame_subframe)
    if found:
        found[3].data.view_perspective = 'CAMERA'
    try:
        with bpy.context.temp_override(window=win):
            bpy.ops.ed.undo_push(message="Animator camera")
    except RuntimeError as e:
        print("Animator Link:", repr(e))
    state.net.send({"type": "done", "id": rid})


# --- Status, preferences, registration ------------------------------------------


def status_text():
    net = state.net
    if net is None:
        return "Animator: off"
    if not net.connected:
        return "Animator: waiting"
    if state.animator_proto not in (None, PROTO):
        return "Animator: update the add-on"
    if state.job is not None:
        return "Animator: busy"
    return "Animator: linked"


def draw_status(self, context):
    linked = state.net is not None and state.net.connected
    self.layout.label(text=status_text(), icon='LINKED' if linked else 'UNLINKED')


class AnimatorLinkPreferences(bpy.types.AddonPreferences):
    bl_idname = __name__

    def draw(self, context):
        self.layout.label(text=status_text())


@persistent
def on_file(*_):
    if state.net is not None:
        state.net.send({"type": "file", "file": file_name()})


def register():
    try:
        bpy.utils.register_class(AnimatorLinkPreferences)
    except (ValueError, RuntimeError):
        pass
    start_net()
    if not bpy.app.timers.is_registered(tick):
        bpy.app.timers.register(tick, first_interval=0.5, persistent=True)
    bpy.types.STATUSBAR_HT_header.append(draw_status)
    for h in (bpy.app.handlers.load_post, bpy.app.handlers.save_post):
        if on_file not in h:
            h.append(on_file)


def unregister():
    for h in (bpy.app.handlers.load_post, bpy.app.handlers.save_post):
        if on_file in h:
            h.remove(on_file)
    try:
        bpy.types.STATUSBAR_HT_header.remove(draw_status)
    except ValueError:
        pass
    if bpy.app.timers.is_registered(tick):
        bpy.app.timers.unregister(tick)
    stop_net()
    try:
        bpy.utils.unregister_class(AnimatorLinkPreferences)
    except RuntimeError:
        pass


if __name__ == "__main__":
    register()
