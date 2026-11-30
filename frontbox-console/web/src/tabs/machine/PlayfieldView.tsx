import { createEffect, createMemo, createRoot, createSignal, For, on, onCleanup, onMount, Show, untrack, type JSX } from 'solid-js'
import * as THREE from 'three'
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js'
import { ledName } from '../../lib/format'
import { LED_OFF, ledColor as machineLedColor } from '../../lib/leds'
import DisplayScreen from '../../components/DisplayScreen'
import { type ConsoleState, driverState, machine } from '../../state/console'
import { displayFrame } from '../../state/displays'
import { cancelPlacing, highlighted, movedPositions, place, placing as placingHardware, type Position } from '../../state/placement'
import { cancelPicking, picking as pickingHardware, takePicked } from '../../state/hardwarePick'
import {
  isInitiallyClosed,
  isSwitchClosed,
  latched,
  pressed,
  pressSwitch,
  release,
  setSwitchClosed,
  toggleLatch,
} from '../../state/switchControl'
import type { DisplayView } from '../../types/generated/DisplayView'
import type { PlaneView } from '../../types/generated/PlaneView'
import './PlayfieldView.css'

type Item = { key: string; name: string; kind: 'Switch' | 'Driver' | 'LED'; location: Position | null }
type Point = Item & { location: Position; moved: boolean }

/** A display, by its place in `machine.displays` */
type ShownDisplay = { index: number; display: DisplayView }
type PlacedDisplay = ShownDisplay & { plane: PlaneView; origin: [number, number]; size: [number, number] }

type SceneData = {
  planes: PlaneView[]
  points: Point[]
  /** Displays drawn on their plane */
  placed: PlacedDisplay[]
  /** Every display, drawn flat over the view */
  screens: ShownDisplay[]
  /** Every switch, driver and LED, located or not, by key */
  items: Map<string, Item>
  unlocated: number
  /** Changes only when something drawn changes, so a fresh `Init` (e.g. on game start) doesn't rebuild the scene */
  signature: string
}

/**
 * A shape per kind of hardware, so they can be told apart from any angle (sizes in inches). The driver ring lies flat
 * and is open in the middle, so a switch under a coil stays visible and clickable.
 */
function hardwareShapes(): Record<Item['kind'] | 'Motor', THREE.BufferGeometry> {
  return {
    LED: new THREE.SphereGeometry(0.3, 16, 12),
    Switch: new THREE.BoxGeometry(0.45, 0.45, 0.45),
    Driver: new THREE.TorusGeometry(0.38, 0.09, 8, 24),
    // not in the hardware definition yet; a motor can, standing upright
    Motor: new THREE.CylinderGeometry(0.26, 0.26, 0.4, 16).rotateX(Math.PI / 2),
  }
}
const PLANE_OPACITY = 0.14
// see-through enough that hardware on the plane stays easy to spot
const IMAGE_OPACITY = 0.5
/** How much larger than its shape a switch, driver or motor's outline is */
const OUTLINE_SCALE = 1.2
/** How much larger than its shape the outline of hardware pointed at in the hardware list is */
const HIGHLIGHT_SCALE = 1.5
/** The dashes of a preview's outline, in inches */
const OUTLINE_DASH = 0.6
const OUTLINE_GAP = 0.4
/** How far the pointer can move between press and release and still count as a click, in pixels */
const CLICK_SLOP = 4

/**
 * Where a camera looking at a plane is, in degrees: `tilt` from straight on toward the player, and `turn` around the
 * plane from the player's side, for a view from a corner
 */
export type ViewAngle = { tilt: number; turn: number }
/** How the camera looking at a plane is angled, unless it's told otherwise */
const FOCUS_ANGLE: ViewAngle = { tilt: 30, turn: 0 }
/** How much room is left around a plane the camera looks at, as a share of the view */
const FOCUS_MARGIN = 1.1
/** How long the camera takes to move to a plane, in milliseconds */
const FOCUS_TIME = 350

function sceneData(state: ConsoleState): SceneData {
  const hw = state.hardware
  const planes = state.planes
  const all: Item[] = hw
    ? [
        ...Object.values(hw.switches.by_id).map((s) => ({ key: `switch:${s.id}`, name: s.name, kind: 'Switch' as const, location: s.location })),
        ...Object.values(hw.drivers.by_id).map((d) => ({ key: `driver:${d.id}`, name: d.name, kind: 'Driver' as const, location: d.location })),
        ...Object.values(hw.lights.by_name).map((l) => ({ key: `led:${l.name}`, name: ledName(l.name), kind: 'LED' as const, location: l.location })),
      ]
    : []
  const points: Point[] = []
  for (const item of all) {
    const moved = movedPositions[item.key]
    const location = moved ?? item.location
    if (location) points.push({ ...item, location, moved: moved !== undefined })
  }
  const placed: PlacedDisplay[] = []
  state.displays.forEach((display, index) => {
    const placement = display.placement
    const plane = placement && planes.find((p) => p.name === placement.plane)
    if (placement && plane) placed.push({ index, display, plane, origin: placement.origin, size: placement.size })
  })
  return {
    planes,
    points,
    placed,
    screens: state.displays.map((display, index) => ({ index, display })),
    items: new Map(all.map((item) => [item.key, item])),
    unlocated: all.length - points.length,
    signature: JSON.stringify([planes, points.map((p) => [p.key, p.location]), state.displays]),
  }
}

/**
 * A group for things placed in cabinet coordinates. Those are left-handed (x right, y toward the front, z up, as
 * the player sees it) while three.js is right-handed, so drawing them as-is mirrors the machine, images included.
 * Flipping x puts it back.
 */
function cabinetGroup() {
  const group = new THREE.Group()
  group.scale.x = -1
  return group
}

/** A plane's surface, its edge running through its corners. Its image is stretched over its extent. */
function planeGeometry(plane: PlaneView) {
  const [w, h] = plane.extent
  const geometry = new THREE.ShapeGeometry(new THREE.Shape(plane.corners.map(([x, y]) => new THREE.Vector2(x, y))))
  // a shape's UVs are its points, so scale them to the extent
  const uv = geometry.attributes.uv
  for (let i = 0; i < uv.count; i++) uv.setXY(i, uv.getX(i) / (w || 1), uv.getY(i) / (h || 1))
  return geometry
}

type Layer = 'axes' | 'planes' | 'artwork' | 'displays' | 'screens' | 'switches' | 'leds' | 'drivers'

const LAYERS: { layer: Layer; label: string; title: string }[] = [
  { layer: 'axes', label: 'Axes', title: "The X/Y/Z axes at the cabinet's origin (0, 0, 0)" },
  { layer: 'planes', label: 'Planes', title: "The machine's surfaces and their outlines" },
  { layer: 'artwork', label: 'Artwork', title: 'Images drawn over the planes, e.g. playfield art' },
  { layer: 'displays', label: 'Displays', title: 'What the displays show, on the machine where they have a place on it' },
  { layer: 'switches', label: 'Switches', title: 'Switch dots' },
  { layer: 'leds', label: 'LEDs', title: 'LED dots' },
  { layer: 'drivers', label: 'Drivers', title: 'Driver dots' },
]

const layerOf = (kind: Item['kind']): Layer => (kind === 'Switch' ? 'switches' : kind === 'Driver' ? 'drivers' : 'leds')

/** A preview is about what a scene draws on, so what it shows is fixed. Displays are only shown where they're placed. */
const PREVIEW_LAYERS: Record<Layer, boolean> = { axes: false, planes: true, artwork: true, displays: true, screens: false, switches: false, leds: true, drivers: false }

// which layers are shown, remembered per browser
const LAYERS_KEY = 'frontbox-console.layers'
function readLayers(shown: Record<Layer, boolean>): Record<Layer, boolean> {
  try {
    return { ...shown, ...JSON.parse(localStorage.getItem(LAYERS_KEY) ?? '{}') }
  } catch {
    return shown
  }
}
function writeLayers(shown: Record<Layer, boolean>) {
  try {
    localStorage.setItem(LAYERS_KEY, JSON.stringify(shown))
  } catch {
    // storage can be unavailable (private windows); the toggles still work for this session
  }
}

/** In inches */
const GIZMO_LENGTH = 8

/** Axes at the cabinet's origin: +x red, +y green, +z blue. Drawn on top so planes never hide it. */
function originGizmo() {
  const group = cabinetGroup()
  const axes = new THREE.AxesHelper(GIZMO_LENGTH)
  const axesMaterial = axes.material as THREE.LineBasicMaterial
  axesMaterial.depthTest = false
  axes.renderOrder = 3
  group.add(axes)

  const label = (text: string, color: string, position: THREE.Vector3) => {
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 64
    const ctx = canvas.getContext('2d')!
    ctx.font = 'bold 44px system-ui, sans-serif'
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    ctx.fillStyle = color
    ctx.fillText(text, 32, 34)
    const sprite = new THREE.Sprite(
      new THREE.SpriteMaterial({ map: new THREE.CanvasTexture(canvas), depthTest: false, transparent: true }),
    )
    sprite.position.copy(position)
    // the group mirrors x; mirror the label back so it reads the right way round
    sprite.scale.set(-2.4, 2.4, 1)
    sprite.renderOrder = 3
    group.add(sprite)
  }
  const tip = GIZMO_LENGTH + 1
  label('X', '#ff5a5a', new THREE.Vector3(tip, 0, 0))
  label('Y', '#5adf5a', new THREE.Vector3(0, tip, 0))
  label('Z', '#5a9cff', new THREE.Vector3(0, 0, tip))
  return group
}

/** Between points on what a preview shows and the pixels they're on. Tracks anything that moves them. */
export type PreviewSpace = {
  /** Where a point is on screen, from the top left of the preview. `null` when it's out of sight. */
  project(point: [number, number]): [number, number] | null
  /** The point under a place on screen, as a pointer event gives it. `null` when there's none. */
  unproject(clientX: number, clientY: number): [number, number] | null
}

/** A coordinate as a Rust f32 literal, to the thousandth of an inch: `32.1`, `0.0`, `-1.145` */
function rustFloat(n: number): string {
  const rounded = Math.round(n * 1000) / 1000 || 0 // `|| 0` folds -0 into 0
  const text = String(rounded)
  return text.includes('.') ? text : `${text}.0`
}

const rustVec3 = ([x, y, z]: Position) => `Vec3::new(${rustFloat(x)}, ${rustFloat(y)}, ${rustFloat(z)})`

/** A cabinet position in a plane's own coordinates: x/y across the plane, z its distance off it */
function relativeTo(plane: PlaneView, position: Position): Position {
  const local = new THREE.Vector3(...position)
    .sub(new THREE.Vector3(...plane.origin))
    .applyQuaternion(new THREE.Quaternion(...plane.rotation).invert())
  return [local.x, local.y, local.z]
}

/** How far off a plane, in inches, a light can be and still count as on it */
const ON_PLANE = 1

/** How many of `positions` are on a plane: inside its edge, and no further off it than `ON_PLANE` */
export function countOnPlane(plane: PlaneView, positions: Position[]): number {
  return positions.filter((position) => {
    const [x, y, z] = relativeTo(plane, position)
    return Math.abs(z) <= ON_PLANE && insidePolygon(plane.corners, x, y)
  }).length
}

/** Whether a point is inside a polygon, by counting the edges a line from it to the right crosses */
function insidePolygon(corners: [number, number][], x: number, y: number): boolean {
  let inside = false
  for (let i = 0, j = corners.length - 1; i < corners.length; j = i++) {
    const [[xi, yi], [xj, yj]] = [corners[i], corners[j]]
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside
  }
  return inside
}

/**
 * A position on a plane as code for the machine: `Vec3::new(..).relative_to(&planes::PLAYFIELD)` when the plane was
 * added with `app_plane!` (which knows its path), otherwise just the `Vec3::new(..)`.
 */
function relativeCode(plane: PlaneView, position: Position): string {
  const vec = rustVec3(relativeTo(plane, position))
  return plane.code ? `${vec}.relative_to(&${plane.code})` : vec
}

type Menu = { x: number; y: number; point: Point }
/** Overlapping switches to choose between, at the pointer */
type Chooser = { x: number; y: number; switches: Point[] }

/** How much larger a switch held from this browser is drawn */
const HELD_SCALE = 1.4

const switchId = (point: Point): number | null => (point.kind === 'Switch' ? Number(point.key.slice('switch:'.length)) : null)

const driverId = (point: Point): number | null => (point.kind === 'Driver' ? Number(point.key.slice('driver:'.length)) : null)

const named = (point: Point) => `${point.name} (${point.kind})`

/** The name of the LED a dot is, or `null` for other hardware */
const ledOf = (point: Point): string | null => (point.key.startsWith('led:') ? point.key.slice('led:'.length) : null)

/** A dot's hover label, including what a left click does to it */
function describe(point: Point): string {
  const id = switchId(point)
  if (id === null) return named(point)
  const [toward, away] = isInitiallyClosed(id) ? ['close', 'open'] : ['open', 'close']
  const action = latched[id] ? `click to ${toward}` : `hold to ${away}, shift-click to latch`
  return `${point.name} (Switch): ${action}`
}

export default function PlayfieldView(props: {
  /**
   * Makes this a preview: LEDs show these colors, as CSS or `null` for off, rather than the machine's. The rest of the
   * hardware sits idle, and can't be pressed or placed.
   */
  ledColor?: (name: string) => string | null
  /**
   * What a preview's displays show, by name, as red, green, blue, and alpha for each pixel. `null` leaves a display
   * dark. Without this, they're dark too.
   */
  displayFrame?: (display: string) => Uint8ClampedArray | null
  /** The plane a preview works on */
  plane?: () => PlaneView | null
  /** The plane a preview's camera looks at, straight on and tilted toward the player. It moves there each time this turns to a plane, coming back to one included. */
  focus?: () => PlaneView | null
  /** Counts the times the camera's been asked back to how it first looks at `focus`, which it goes back to as this changes */
  refocus?: () => number
  /** How the camera looking at `focus` is angled. `FOCUS_ANGLE` without it. */
  focusAngle?: () => ViewAngle
  /** Closed loops of points to outline on the plane, in the plane's units, such as a ring's edge and its hole */
  outline?: () => [number, number][][]
  /** Drawn over a preview, with the plane as the space to work in */
  overlay?: (space: PreviewSpace) => JSX.Element
  /** A click on a preview that didn't move the camera, with the point it landed on, if any, on the plane */
  onClickPlane?: (point: [number, number] | null) => void
  /** A preview's right-click on its plane, with the point on it and where the pointer is in the window */
  onContextPlane?: (point: [number, number] | null, x: number, y: number) => void
  /** Where the pointer is on a preview plane as it moves, `null` once it leaves. Returns whether a click there would do something, which the cursor shows. */
  onHoverPlane?: (point: [number, number] | null) => boolean
  /** A click on one of a preview's LEDs, by name, while choosing lights by clicking them. It's then not a click on the plane. */
  onClickLight?: (name: string) => void
  /** Whether a preview's LEDs are being chosen by clicking them */
  choosingLights?: () => boolean
}) {
  let container!: HTMLDivElement
  // bumped whenever points on the plane move on screen
  const [viewMoved, setViewMoved] = createSignal(0)
  let toScreen: PreviewSpace['project'] = () => null
  let fromScreen: PreviewSpace['unproject'] = () => null
  const space: PreviewSpace = {
    project: (point) => {
      viewMoved()
      return toScreen(point)
    },
    unproject: (clientX, clientY) => fromScreen(clientX, clientY),
  }
  const preview = props.ledColor !== undefined
  const ledColor = (name: string) => (props.ledColor ?? machineLedColor)(name)
  const placing = () => (preview ? null : placingHardware())
  const data = createMemo(() => sceneData(machine), undefined, { equals: (a, b) => a.signature === b.signature })
  const [hovered, setHovered] = createSignal<{ name: string; x: number; y: number } | null>(null)
  const [menu, setMenu] = createSignal<Menu | null>(null)
  const [chooser, setChooser] = createSignal<Chooser | null>(null)
  // set once the scene is up; used by the chooser
  let startPress: (id: number, latch: boolean) => void = () => {}
  const [toast, setToast] = createSignal<string | null>(null)
  const [layers, setLayers] = createSignal(
    preview ? PREVIEW_LAYERS : readLayers({ axes: true, planes: true, artwork: true, displays: true, screens: true, switches: true, leds: true, drivers: true }),
  )
  const toggleLayer = (layer: Layer) => setLayers((shown) => ({ ...shown, [layer]: !shown[layer] }))
  const placingName = () => {
    const key = placing()
    return key ? (data().items.get(key)?.name ?? key) : null
  }

  let toastTimer: ReturnType<typeof setTimeout> | undefined
  function showToast(text: string) {
    clearTimeout(toastTimer)
    setToast(text)
    toastTimer = setTimeout(() => setToast(null), 2500)
  }

  async function copy(text: string) {
    setMenu(null)
    try {
      await navigator.clipboard.writeText(text)
      showToast(`Copied ${text}`)
    } catch {
      showToast(`Couldn't reach the clipboard: ${text}`)
    }
  }

  onMount(() => {
    const css = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim()

    const renderer = new THREE.WebGLRenderer({ antialias: true })
    renderer.setPixelRatio(window.devicePixelRatio)
    container.prepend(renderer.domElement)
    const canvas = renderer.domElement

    const scene = new THREE.Scene()
    const camera = new THREE.PerspectiveCamera(40, 1, 0.5, 2000)
    // the cabinet's z is up
    camera.up.set(0, 0, 1)
    const controls = new OrbitControls(camera, renderer.domElement)

    // Draw at most once per screen refresh. Changes can arrive many times a frame (LED colors come in batches of
    // 24, so one LED frame is several messages); redrawing for each would queue up GPU work and fall behind.
    let frameRequested = false
    const render = () => {
      if (frameRequested) return
      frameRequested = true
      requestAnimationFrame(() => {
        frameRequested = false
        renderer.render(scene, camera)
      })
    }
    controls.addEventListener('change', render)
    controls.addEventListener('change', () => setViewMoved((moves) => moves + 1))

    // the cabinet's origin, so positions can be checked against the code. Kept out of `content` so it isn't rebuilt
    // or counted when framing the camera.
    const origin = originGizmo()
    scene.add(origin)

    // kept out of `content` for the same reason. Drawn on top, as it often runs along the plane's own edges.
    const dashedMaterial = new THREE.LineDashedMaterial({ dashSize: OUTLINE_DASH, gapSize: OUTLINE_GAP, depthTest: false })
    // placed on the plane, with a dashed line for each loop of the outline in it
    const outlineFrame = new THREE.Group()
    const dashedGroup = cabinetGroup()
    dashedGroup.add(outlineFrame)
    scene.add(dashedGroup)

    // everything drawn for the current data, so it can be torn down on a rebuild
    let content = cabinetGroup()
    scene.add(content)
    const dots = new Map<THREE.Object3D, Point>()
    const planeMeshes: THREE.Mesh[] = []
    // A plane's surface shows its image while the artwork layer is on, or is drawn empty while the planes layer is
    // on. Its outline belongs to the planes layer.
    const planeViews: { mesh: THREE.Mesh; material: THREE.MeshBasicMaterial; edges: THREE.LineSegments; image: THREE.Texture | null }[] = []
    const textures = new Map<string, THREE.Texture>()
    const textureLoader = new THREE.TextureLoader()
    // a display on its plane, showing each frame as it arrives
    const displayViews: { mesh: THREE.Mesh; material: THREE.MeshBasicMaterial; texture: THREE.DataTexture }[] = []
    let disposeDisplayEffects: (() => void) | undefined
    const shapes = hardwareShapes()
    const shapeGeometries = new Set<THREE.BufferGeometry>(Object.values(shapes))
    const ghostMaterial = new THREE.MeshBasicMaterial({ transparent: true, opacity: 0.8 })
    // drawn on the back faces of a slightly larger copy of a shape, so it shows as a rim around it
    const outlineMaterial = new THREE.MeshBasicMaterial({ side: THREE.BackSide })
    // Drawn before the dots and through everything, so the highlight shows as a rim even behind a plane
    const highlightMaterial = new THREE.MeshBasicMaterial({ side: THREE.BackSide, depthTest: false, depthWrite: false })
    const highlight = new THREE.Mesh(shapes.LED, highlightMaterial)
    highlight.renderOrder = 0
    highlight.raycast = () => {}
    highlight.visible = false
    // theme colors, read once per theme change rather than per dot
    const palette = { dot: '', moved: '', hover: '', active: '', plane: '' }
    const planeMaterials: THREE.MeshBasicMaterial[] = []
    const lineMaterials: THREE.LineBasicMaterial[] = []
    let fitted = false
    let hoveredDot: THREE.Mesh | null = null
    // the per-LED color effects for the current dots, torn down on a rebuild
    let disposeDotEffects: (() => void) | undefined

    // the dot following the cursor while placing hardware
    const ghost = new THREE.Mesh(shapes.LED, ghostMaterial)
    ghost.renderOrder = 2
    ghost.visible = false
    let ghostPosition: Position | null = null

    /**
     * Each dot has its own material so it can show its own state. Hovered wins, then moved (not yet in the machine's
     * code), then live state: green for a closed switch or an active driver (on, or just fired), an LED's color (black
     * when it has none). Otherwise the default gray. A switch held from this browser is drawn larger, so a press shows
     * before the machine confirms it.
     */
    function paint(dot: THREE.Mesh) {
      const point = dots.get(dot)
      if (!point) return
      const id = switchId(point)
      const live =
        point.kind === 'LED'
          ? (ledColor(point.key.slice('led:'.length)) ?? LED_OFF)
          : !preview &&
            (id !== null ? isSwitchClosed(id) : driverState(Number(point.key.slice('driver:'.length))) !== 'Off') &&
            palette.active
      const color = dot === hoveredDot ? palette.hover : point.moved ? palette.moved : live || palette.dot
      ;(dot.material as THREE.MeshBasicMaterial).color.set(color)
      dot.scale.setScalar(!preview && id !== null && (pressed() === id || latched[id]) ? HELD_SCALE : 1)
    }

    function texture(url: string) {
      let tex = textures.get(url)
      if (!tex) {
        tex = textureLoader.load(url, render)
        // images are laid out with their top-left at the plane's origin, +y running down the image
        tex.flipY = false
        tex.colorSpace = THREE.SRGBColorSpace
        textures.set(url, tex)
      }
      return tex
    }

    function applyTheme() {
      scene.background = new THREE.Color(css('--bg'))
      lineMaterials.forEach((m) => m.color.set(css('--plane')))
      palette.dot = css('--hw-dot')
      palette.moved = css('--warn')
      palette.hover = css('--accent')
      palette.active = css('--ok')
      palette.plane = css('--plane')
      outlineMaterial.color.set(css('--hw-outline'))
      highlightMaterial.color.set(css('--hw-highlight'))
      ghostMaterial.color.set(css('--accent'))
      dashedMaterial.color.set(css('--accent'))
      untrack(() => dots.forEach((_, dot) => paint(dot as THREE.Mesh)))
      stylePlanes()
      render()
    }

    function stylePlanes() {
      const shown = untrack(layers)
      for (const { mesh, material, edges, image } of planeViews) {
        const art = shown.artwork ? image : null
        mesh.visible = art !== null || shown.planes
        edges.visible = shown.planes
        if (material.map !== art) {
          material.map = art
          material.needsUpdate = true
        }
        material.opacity = art ? IMAGE_OPACITY : PLANE_OPACITY
        material.color.set(art ? 0xffffff : palette.plane)
      }
    }

    /** Outline the hardware pointed at in the hardware list, when its dot is shown */
    function applyHighlight() {
      const key = untrack(highlighted)
      const dot = key ? [...dots].find(([dot, point]) => point.key === key && dot.visible)?.[0] : undefined
      highlight.visible = dot !== undefined
      if (dot) {
        highlight.geometry = (dot as THREE.Mesh).geometry
        highlight.position.copy(dot.position)
        highlight.scale.setScalar(dot.scale.x * HIGHLIGHT_SCALE)
      }
      render()
    }

    function disposeDisplays() {
      disposeDisplayEffects?.()
      displayViews.forEach(({ material, texture }) => {
        material.dispose()
        texture.dispose()
      })
      displayViews.length = 0
    }

    function build({ planes, points, placed }: SceneData) {
      scene.remove(content)
      content.traverse((obj) => {
        if (obj instanceof THREE.Mesh || obj instanceof THREE.LineSegments) {
          if (!shapeGeometries.has(obj.geometry)) obj.geometry.dispose()
        }
      })
      planeMaterials.forEach((m) => m.dispose())
      lineMaterials.forEach((m) => m.dispose())
      dots.forEach((_, dot) => ((dot as THREE.Mesh).material as THREE.Material).dispose())
      disposeDisplays()
      planeMaterials.length = 0
      lineMaterials.length = 0
      planeMeshes.length = 0
      planeViews.length = 0
      dots.clear()
      hoveredDot = null
      content = cabinetGroup()

      for (const plane of planes) {
        const geometry = planeGeometry(plane)
        // map, opacity and color are set by `stylePlanes`, as they depend on the layers shown
        const material = new THREE.MeshBasicMaterial({
          transparent: true,
          side: THREE.DoubleSide,
          // planes never hide the dots
          depthWrite: false,
        })
        const line = new THREE.LineBasicMaterial()
        planeMaterials.push(material)
        lineMaterials.push(line)
        const mesh = new THREE.Mesh(geometry, material)
        const edges = new THREE.LineSegments(new THREE.EdgesGeometry(geometry), line)
        planeMeshes.push(mesh)
        planeViews.push({ mesh, material, edges, image: plane.image ? texture(plane.image) : null })
        for (const obj of [mesh, edges]) {
          obj.position.set(...plane.origin)
          obj.quaternion.set(...plane.rotation)
          content.add(obj)
        }
      }

      for (const { display, plane, origin: [x, y], size: [w, h] } of placed) {
        // Its first row is at the plane's lower y, as with a plane's image, unless the plane stands with its y running
        // up the machine. Then the display is turned so its top is up.
        const upright = new THREE.Vector3(0, 1, 0).applyQuaternion(new THREE.Quaternion(...plane.rotation)).z > 0
        // black until its first frame
        const texture = new THREE.DataTexture(new Uint8Array(display.width * display.height * 4), display.width, display.height)
        texture.magFilter = THREE.NearestFilter
        texture.colorSpace = THREE.SRGBColorSpace
        texture.needsUpdate = true
        // pulled toward the camera so the plane, drawn after it, doesn't wash over it
        const material = new THREE.MeshBasicMaterial({
          map: texture,
          side: THREE.DoubleSide,
          polygonOffset: true,
          polygonOffsetFactor: -1,
          polygonOffsetUnits: -4,
        })
        const geometry = new THREE.PlaneGeometry(w, h).scale(1, upright ? -1 : 1, 1).translate(x + w / 2, y + h / 2, 0)
        const mesh = new THREE.Mesh(geometry, material)
        mesh.position.set(...plane.origin)
        mesh.quaternion.set(...plane.rotation)
        displayViews.push({ mesh, material, texture })
        content.add(mesh)
      }
      disposeDisplayEffects = createRoot((dispose) => {
        placed.forEach(({ index, display }, i) => {
          const { texture } = displayViews[i]
          createEffect(() => {
            const frame = preview ? (props.displayFrame?.(display.name) ?? null) : displayFrame(index)
            if (frame && frame.length === texture.image.data?.length) texture.image.data.set(frame)
            // a preview's display goes dark when the scene stops drawing on it
            else if (!frame && preview) texture.image.data?.fill(0)
            else return
            texture.needsUpdate = true
            render()
          })
        })
        return dispose
      })

      for (const point of points) {
        const dot = new THREE.Mesh(shapes[point.kind], new THREE.MeshBasicMaterial())
        dot.position.set(...point.location)
        dot.renderOrder = 1
        // LEDs are sphere-shaped and lit up, so they stand out without one
        if (point.kind !== 'LED') {
          const outline = new THREE.Mesh(shapes[point.kind], outlineMaterial)
          outline.scale.setScalar(OUTLINE_SCALE)
          outline.renderOrder = 1
          // part of the dot for looks only: hovering and clicking still find the dot itself
          outline.raycast = () => {}
          dot.add(outline)
        }
        dots.set(dot, point)
        content.add(dot)
      }

      // one small effect per dot, so a change repaints only that dot
      disposeDotEffects?.()
      disposeDotEffects = createRoot((dispose) => {
        dots.forEach((_, dot) => {
          createEffect(() => {
            paint(dot as THREE.Mesh)
            render()
          })
        })
        return dispose
      })

      content.add(ghost)
      content.add(highlight)
      applyLayers()
      scene.add(content)
      // frame the machine the first time there's something to show, then leave the camera to the user
      if (!fitted && (planes.length > 0 || points.length > 0)) {
        const focus = untrack(() => props.focus?.())
        if (focus) focusOn(focus, false)
        else fitCamera()
        fitted = true
      }
      applyTheme()
    }

    function applyLayers() {
      const shown = untrack(layers)
      origin.visible = shown.axes
      stylePlanes()
      displayViews.forEach(({ mesh }) => (mesh.visible = shown.displays))
      dots.forEach((point, dot) => (dot.visible = shown[layerOf(point.kind)]))
      applyHighlight()
    }

    function fitCamera() {
      const box = new THREE.Box3().setFromObject(content)
      const center = box.getCenter(new THREE.Vector3())
      const size = box.getSize(new THREE.Vector3()).length()
      controls.target.copy(center)
      // from the front-left, a little above, like standing at the machine
      camera.position.copy(center).add(new THREE.Vector3(0.35, 1.1, 0.75).normalize().multiplyScalar(size * 1.3))
      controls.update()
    }

    // a plane to look at once the view has a size, as it has none while hidden
    let pendingFocus: PlaneView | null = null
    let stopFocusing: (() => void) | undefined

    /**
     * Points the camera at a plane straight on, then tilts it by `focusAngle` toward the player (to the front and up),
     * turned around the plane to one side as it says, with
     * all of the plane in view. `animate` moves it there over `FOCUS_TIME` rather than at once.
     */
    function focusOn(plane: PlaneView, animate: boolean) {
      const { width, height } = container.getBoundingClientRect()
      if (width === 0 || height === 0) {
        pendingFocus = plane
        return
      }
      resize()
      stopFocusing?.()
      // cabinet coordinates to the scene's, which mirror x
      const toScene = (v: THREE.Vector3) => v.set(-v.x, v.y, v.z)
      const rotation = new THREE.Quaternion(...plane.rotation)
      const corners = plane.corners.map(([x, y]) => toScene(new THREE.Vector3(x, y, 0).applyQuaternion(rotation).add(new THREE.Vector3(...plane.origin))))
      const center = new THREE.Box3().setFromPoints(corners).getCenter(new THREE.Vector3())
      const player = new THREE.Vector3(0, 1, 1).normalize()
      const normal = toScene(new THREE.Vector3(0, 0, 1).applyQuaternion(rotation))
      if (normal.dot(player) < 0) normal.negate()
      const toward = player.clone().addScaledVector(normal, -player.dot(normal))
      const angle = untrack(() => props.focusAngle?.()) ?? FOCUS_ANGLE
      const tilt = THREE.MathUtils.degToRad(angle.tilt)
      if (toward.lengthSq() > 1e-6) toward.normalize().applyAxisAngle(normal, THREE.MathUtils.degToRad(angle.turn))
      const direction = toward.lengthSq() < 1e-6 ? normal : normal.clone().multiplyScalar(Math.cos(tilt)).addScaledVector(toward, Math.sin(tilt))
      // far enough back that each corner is inside the view, with a margin
      const forward = direction.clone().negate()
      const right = forward.clone().cross(camera.up)
      if (right.lengthSq() < 1e-6) right.set(1, 0, 0)
      right.normalize()
      const up = right.clone().cross(forward)
      const tall = Math.tan(THREE.MathUtils.degToRad(camera.fov) / 2) / FOCUS_MARGIN
      const wide = tall * camera.aspect
      const distance = Math.max(
        ...corners.map((corner) => {
          const offset = corner.clone().sub(center)
          return Math.max(Math.abs(offset.dot(right)) / wide, Math.abs(offset.dot(up)) / tall) - offset.dot(forward)
        }),
      )
      const position = center.clone().addScaledVector(direction, distance)
      if (!animate) {
        controls.target.copy(center)
        camera.position.copy(position)
        controls.update()
        return
      }
      const [fromTarget, fromPosition] = [controls.target.clone(), camera.position.clone()]
      const started = performance.now()
      let frame = 0
      const step = () => {
        const t = Math.min((performance.now() - started) / FOCUS_TIME, 1)
        const eased = 1 - (1 - t) ** 3
        controls.target.lerpVectors(fromTarget, center, eased)
        camera.position.lerpVectors(fromPosition, position, eased)
        controls.update()
        frame = t < 1 ? requestAnimationFrame(step) : 0
      }
      // the user taking the camera ends the move where it is
      const stop = () => {
        cancelAnimationFrame(frame)
        controls.removeEventListener('start', stop)
        stopFocusing = undefined
      }
      controls.addEventListener('start', stop)
      stopFocusing = stop
      frame = requestAnimationFrame(step)
    }

    function clearOutline() {
      for (const line of [...outlineFrame.children] as THREE.Line[]) {
        line.geometry.dispose()
        outlineFrame.remove(line)
      }
    }

    function applyOutline() {
      const plane = props.plane?.()
      const loops = (props.outline?.() ?? []).filter((points) => points.length > 0)
      if (plane) {
        outlineFrame.position.set(...plane.origin)
        outlineFrame.quaternion.set(...plane.rotation)
      }
      clearOutline()
      if (plane) {
        for (const points of loops) {
          const loop = [...points, points[0]].map(([x, y]) => new THREE.Vector3(x, y, 0))
          const line = new THREE.Line(new THREE.BufferGeometry().setFromPoints(loop), dashedMaterial)
          line.renderOrder = 3
          line.computeLineDistances()
          outlineFrame.add(line)
        }
      }
      setViewMoved((moves) => moves + 1)
      render()
    }

    toScreen = ([x, y]) => {
      const { clientWidth, clientHeight } = canvas
      outlineFrame.updateWorldMatrix(true, false)
      camera.updateMatrixWorld()
      const at = outlineFrame.localToWorld(new THREE.Vector3(x, y, 0)).project(camera)
      if (at.z > 1) return null
      return [((at.x + 1) / 2) * clientWidth, ((1 - at.y) / 2) * clientHeight]
    }

    fromScreen = (clientX, clientY) => {
      aim({ clientX, clientY } as MouseEvent)
      outlineFrame.updateWorldMatrix(true, false)
      const corners = [[0, 0], [1, 0], [0, 1]].map(([x, y]) => outlineFrame.localToWorld(new THREE.Vector3(x, y, 0)))
      const surface = new THREE.Plane().setFromCoplanarPoints(corners[0], corners[1], corners[2])
      const hit = raycaster.ray.intersectPlane(surface, new THREE.Vector3())
      if (!hit) return null
      const { x, y } = outlineFrame.worldToLocal(hit)
      return [x, y]
    }

    function resize() {
      const { width, height } = container.getBoundingClientRect()
      if (width === 0 || height === 0) return
      renderer.setSize(width, height, false)
      camera.aspect = width / height
      camera.updateProjectionMatrix()
      setViewMoved((moves) => moves + 1)
      render()
      if (pendingFocus) {
        const plane = pendingFocus
        pendingFocus = null
        focusOn(plane, false)
      }
    }
    const resizeObserver = new ResizeObserver(resize)
    resizeObserver.observe(container)

    const raycaster = new THREE.Raycaster()
    const pointer = new THREE.Vector2()
    function aim(e: MouseEvent) {
      const rect = renderer.domElement.getBoundingClientRect()
      pointer.set(((e.clientX - rect.left) / rect.width) * 2 - 1, -((e.clientY - rect.top) / rect.height) * 2 + 1)
      raycaster.setFromCamera(pointer, camera)
    }
    /** Every shown dot under the pointer, nearest first. Hidden dots can't be hovered or clicked. */
    const dotsUnder = (e: MouseEvent) => {
      aim(e)
      const shown = [...dots.keys()].filter((dot) => dot.visible)
      return raycaster.intersectObjects(shown).map((hit) => hit.object as THREE.Mesh)
    }
    const dotUnder = (e: MouseEvent) => dotsUnder(e)[0]
    const choosingLights = () => untrack(() => props.choosingLights?.() === true)
    /** The switches under the pointer: the only dots a left click acts on */
    const switchesUnder = (e: MouseEvent) =>
      dotsUnder(e)
        .map((dot) => dots.get(dot)!)
        .filter((point) => switchId(point) !== null)

    function setHoveredDot(dot: THREE.Mesh | null) {
      if (dot === hoveredDot) return
      const previous = hoveredDot
      hoveredDot = dot
      untrack(() => {
        if (previous) paint(previous)
        if (dot) paint(dot)
      })
      render()
    }

    function onPointerMove(e: PointerEvent) {
      if (placing()) {
        // slide the ghost across whichever plane is under the cursor
        aim(e)
        const hit = raycaster.intersectObjects(planeMeshes.filter((mesh) => mesh.visible))[0]
        ghost.visible = hit !== undefined
        if (hit) {
          const local = content.worldToLocal(hit.point.clone())
          ghost.position.copy(local)
          ghostPosition = [local.x, local.y, local.z]
        } else {
          ghostPosition = null
        }
        render()
        return
      }
      // everything under the pointer is listed, so overlapping hardware is visible before clicking
      const hits = dotsUnder(e)
      setHoveredDot(hits[0] ?? null)
      const label = hits.map((dot) => (preview ? named : describe)(dots.get(dot)!)).join(' · ')
      setHovered(hits.length > 0 ? { name: label, x: e.clientX, y: e.clientY } : null)
      const clickable = preview
        ? (choosingLights() && hits.some((dot) => ledOf(dots.get(dot)!) !== null)) || props.onHoverPlane?.(fromScreen(e.clientX, e.clientY)) === true
        : untrack(pickingHardware) === 'driver'
          ? hits.some((dot) => driverId(dots.get(dot)!) !== null)
          : hits.some((dot) => switchId(dots.get(dot)!) !== null)
      canvas.style.cursor = clickable ? 'pointer' : ''
    }

    /**
     * A left press on a switch holds it away from its initial state (closes most) until the press ends; with shift it
     * latches there (or goes back, if latched).
     * Listened for on the container before it reaches the canvas, so a press on a switch never starts an orbit.
     * When switches overlap, a chooser opens instead.
     */
    function onPressStart(e: PointerEvent) {
      if (preview || e.target !== canvas || e.button !== 0 || placing()) return
      // while a driver is being chosen, such as for a macro's step, a click on one chooses the nearest
      if (untrack(pickingHardware) === 'driver') {
        const driver = dotsUnder(e)
          .map((dot) => driverId(dots.get(dot)!))
          .find((id) => id !== null)
        if (driver === undefined || driver === null) return
        e.stopPropagation()
        takePicked('driver', driver)
        return
      }
      const switches = switchesUnder(e)
      if (switches.length === 0) return
      e.stopPropagation()
      setMenu(null)
      if (switches.length > 1) {
        const rect = container.getBoundingClientRect()
        setHovered(null)
        setChooser({ x: e.clientX - rect.left, y: e.clientY - rect.top, switches })
        return
      }
      startPress(switchId(switches[0])!, e.shiftKey)
    }

    function onPointerLeave() {
      setHoveredDot(null)
      setHovered(null)
      props.onHoverPlane?.(null)
    }

    // a press that barely moves is a click; anything more is the camera being dragged
    let pressedAt: { x: number; y: number } | null = null
    const isClick = (e: MouseEvent) => pressedAt !== null && Math.hypot(e.clientX - pressedAt.x, e.clientY - pressedAt.y) < CLICK_SLOP
    function onPointerDown(e: PointerEvent) {
      pressedAt = { x: e.clientX, y: e.clientY }
      setMenu(null)
      setChooser(null)
    }
    function onPointerUp(e: PointerEvent) {
      const key = placing()
      if (key && e.button === 0 && isClick(e) && ghostPosition) {
        place(key, ghostPosition)
      }
      if (!preview || e.button !== 0 || !isClick(e)) return
      // while lights are being chosen, a click is only for them, so one that misses doesn't select something else
      if (!choosingLights()) return props.onClickPlane?.(fromScreen(e.clientX, e.clientY))
      const light = dotsUnder(e).map((dot) => ledOf(dots.get(dot)!)).find((name) => name !== null)
      if (light) props.onClickLight?.(light)
    }

    function onContextMenu(e: MouseEvent) {
      e.preventDefault()
      // releasing a right-drag (panning) also fires this
      if (!isClick(e) || placing()) return
      if (preview) {
        props.onContextPlane?.(fromScreen(e.clientX, e.clientY), e.clientX, e.clientY)
        return
      }
      const hit = dotUnder(e)
      const point = hit && dots.get(hit)
      if (!point) return
      const rect = container.getBoundingClientRect()
      setHovered(null)
      setMenu({ x: e.clientX - rect.left, y: e.clientY - rect.top, point })
    }

    // A press is released on pointer-up anywhere, a cancelled pointer, or the window losing focus
    const endPress = () => {
      release()
      window.removeEventListener('pointerup', endPress)
      window.removeEventListener('pointercancel', endPress)
      window.removeEventListener('blur', endPress)
    }
    startPress = (id, latch) => {
      // a switch being chosen, such as for a macro's step, isn't pressed
      if (takePicked('switch', id)) return
      // any click on a latched switch puts it back
      if (latch || latched[id]) {
        toggleLatch(id)
        return
      }
      pressSwitch(id)
      window.addEventListener('pointerup', endPress)
      window.addEventListener('pointercancel', endPress)
      window.addEventListener('blur', endPress)
    }

    function onKeyDown(e: KeyboardEvent) {
      if (e.key !== 'Escape') return
      if (placing()) cancelPlacing()
      cancelPicking()
      setMenu(null)
      setChooser(null)
    }

    container.addEventListener('pointerdown', onPressStart, { capture: true })
    canvas.addEventListener('pointermove', onPointerMove)
    canvas.addEventListener('pointerleave', onPointerLeave)
    canvas.addEventListener('pointerdown', onPointerDown)
    canvas.addEventListener('pointerup', onPointerUp)
    canvas.addEventListener('contextmenu', onContextMenu)
    window.addEventListener('keydown', onKeyDown)

    // entering and leaving placement
    createEffect(() => {
      const key = placing()
      // the ghost takes the shape of what's being placed
      const kind = key ? untrack(data).items.get(key)?.kind : undefined
      ghost.geometry = shapes[kind ?? 'LED']
      setHoveredDot(null)
      setHovered(null)
      ghost.visible = false
      ghostPosition = null
      canvas.style.cursor = key ? 'crosshair' : ''
      render()
    })

    // follow the theme, whether it comes from the OS or a data-theme attribute
    const darkQuery = matchMedia('(prefers-color-scheme: dark)')
    darkQuery.addEventListener('change', applyTheme)
    const themeObserver = new MutationObserver(applyTheme)
    themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })

    createEffect(() => build(data()))
    // by name, as the machine sends its planes again when it restarts
    const focusName = createMemo(() => props.focus?.()?.name ?? null)
    createEffect(on(focusName, (name) => {
      const plane = untrack(() => props.focus?.())
      if (name !== null && plane && fitted) focusOn(plane, true)
    }, { defer: true }))
    createEffect(on(() => props.refocus?.(), () => {
      const plane = untrack(() => props.focus?.())
      if (plane && fitted) focusOn(plane, true)
    }, { defer: true }))
    createEffect(applyOutline)
    createEffect(() => {
      if (!preview) writeLayers(layers())
      applyLayers()
    })
    createEffect(() => {
      highlighted()
      applyHighlight()
    })
    resize()

    onCleanup(() => {
      origin.traverse((obj) => {
        if (obj instanceof THREE.LineSegments || obj instanceof THREE.Sprite) {
          obj.geometry.dispose()
          const material = obj.material as THREE.Material & { map?: THREE.Texture | null }
          material.map?.dispose()
          material.dispose()
        }
      })
      window.removeEventListener('keydown', onKeyDown)
      container.removeEventListener('pointerdown', onPressStart, { capture: true })
      endPress()
      disposeDotEffects?.()
      disposeDisplays()
      resizeObserver.disconnect()
      themeObserver.disconnect()
      darkQuery.removeEventListener('change', applyTheme)
      stopFocusing?.()
      controls.dispose()
      textures.forEach((t) => t.dispose())
      shapeGeometries.forEach((geometry) => geometry.dispose())
      dots.forEach((_, dot) => ((dot as THREE.Mesh).material as THREE.Material).dispose())
      clearOutline()
      dashedMaterial.dispose()
      ghostMaterial.dispose()
      outlineMaterial.dispose()
      highlightMaterial.dispose()
      renderer.dispose()
      clearTimeout(toastTimer)
    })
  })

  return (
    <div class="playfield-view" ref={container}>
      {props.overlay?.(space)}
      <Show when={!preview}>
        <div class="view-toggles" role="group" aria-label="Show in the 3D view">
          <For each={LAYERS}>
            {({ layer, label, title }) => (
              <button type="button" class="view-toggle" aria-pressed={layers()[layer]} title={title} onClick={() => toggleLayer(layer)}>
                {label}
              </button>
            )}
          </For>
        </div>
      </Show>
      <Show when={!preview && data().screens.length > 0}>
        <div class="display-screens">
          <button type="button" class="view-toggle" aria-pressed={layers().screens} onClick={() => toggleLayer('screens')}>
            {layers().screens ? 'Hide displays' : 'Show displays'}
          </button>
          <Show when={layers().screens}>
            <For each={data().screens}>{({ index, display }) => <DisplayScreen display={display} index={index} />}</For>
          </Show>
        </div>
      </Show>
      <Show when={data().planes.length === 0 && data().points.length === 0 && data().screens.length === 0}>
        <p class="notice empty">
          Nothing to draw yet. Give hardware a <code>location</code>, or add planes with <code>WebTracer::plane</code>.
        </p>
      </Show>
      <Show when={placingName()}>
        {(name) => (
          <p class="placing-hint">
            Placing <strong>{name()}</strong>: click a plane to drop it, <kbd>Esc</kbd> to cancel
          </p>
        )}
      </Show>
      <Show when={!preview && pickingHardware()}>
        {(kind) => (
          <p class="placing-hint">
            Click a {kind()} to choose it, <kbd>Esc</kbd> to cancel
          </p>
        )}
      </Show>
      {/* a scene preview has no use for where hardware is */}
      <Show when={!preview && data().unlocated > 0 && data().points.length > 0}>
        <p class="unlocated">{data().unlocated} items have no location</p>
      </Show>
      <Show when={hovered()}>
        {(h) => (
          <div class="info-tip-content playfield-tip" style={{ left: `${h().x + 12}px`, top: `${h().y + 12}px` }}>
            {h().name}
          </div>
        )}
      </Show>
      <Show when={menu()}>
        {(m) => (
          <div class="dot-menu" role="menu" style={{ left: `${m().x}px`, top: `${m().y}px` }}>
            <p class="dot-menu-title">
              {m().point.name} ({m().point.kind})
            </p>
            {/* switch ids start at 0, so the id can't be the `when` itself */}
            <Show when={!preview && switchId(m().point) !== null}>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  const id = switchId(m().point)!
                  setSwitchClosed(id, !isSwitchClosed(id))
                  setMenu(null)
                }}
              >
                {isSwitchClosed(switchId(m().point)!) ? 'Open switch' : 'Close switch'}
              </button>
            </Show>
            <button type="button" role="menuitem" onClick={() => copy(rustVec3(m().point.location))}>
              Copy Vec3
            </button>
            <For each={data().planes}>
              {(plane) => (
                <button type="button" role="menuitem" onClick={() => copy(relativeCode(plane, m().point.location))}>
                  Copy Vec3 relative to {plane.name}
                </button>
              )}
            </For>
          </div>
        )}
      </Show>
      <Show when={chooser()}>
        {(c) => (
          <div class="dot-menu" role="menu" aria-label="Choose a switch" style={{ left: `${c().x}px`, top: `${c().y}px` }}>
            <p class="dot-menu-title">Switches here</p>
            <For each={c().switches}>
              {(point) => (
                <button
                  type="button"
                  role="menuitem"
                  // pressing here acts like pressing the dot: held until release, shift to latch
                  onPointerDown={(e) => {
                    startPress(switchId(point)!, e.shiftKey)
                    setChooser(null)
                  }}
                >
                  {point.name}
                </button>
              )}
            </For>
          </div>
        )}
      </Show>
      <Show when={toast()}>
        {(text) => (
          <p class="playfield-toast" role="status">
            {text()}
          </p>
        )}
      </Show>
    </div>
  )
}
