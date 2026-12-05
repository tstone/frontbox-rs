import { createTreeCollection, TreeView } from '@ark-ui/solid/tree-view'
import { createEffect, createMemo, createSignal, For, onCleanup, Show } from 'solid-js'
import * as icons from '../../components/icons'
import { machine } from '../../state/console'
import { refreshContentFonts } from '../../state/contentFonts'
import { refreshContentImages } from '../../state/contentImages'
import { addContentScene, deleteContentScene, readContentScene, refreshContentScenes } from '../../state/contentScenes'
import { refreshContentSounds } from '../../state/contentSounds'
import { deleteResourceFile, moveResourceFile, refreshResources, resources, resourcesFailed } from '../../state/resources'
import ConfirmDialog from '../scenes/ConfirmDialog'
import SceneEditor from '../scenes/SceneEditor'
import SceneNameDialog, { SceneNameButton } from '../scenes/SceneNameDialog'
import '../scenes/ScenesTab.css'
import AddFilesDialog from './AddFilesDialog'
import { isFile, isFileKind, itemsOf, KINDS, kindInfo, sourceTag, sourceTitle, type Item, type Kind } from './kinds'
import MoveDialog from './MoveDialog'
import PalettePanel from './PalettePanel'
import ResourcePreview, { AddFontButton } from './ResourcePreview'
import './ResourcesTab.css'

/** A new scene, which has no layers until they're added in the editor */
const EMPTY_SCENE = `Scene(
  version: 2,
  layers: [],
)
`

/** What else shows a kind's items, read again once one changes */
const REFRESH: Partial<Record<Kind, () => Promise<void>>> = {
  scenes: refreshContentScenes,
  images: refreshContentImages,
  fonts: refreshContentFonts,
  sounds: refreshContentSounds,
}

/** How many of the scenes opened most recently the sidebar lists */
const RECENT_SHOWN = 5

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

// Each of these outlives the list, which is gone while a scene is open
const [kind, setKind] = createSignal<Kind>('scenes')
// what's shown for each kind, by its item's key
const [selected, setSelected] = createSignal<Partial<Record<Kind, string>>>({})
// Tracks what's collapsed rather than what's expanded, so new folders start open
const [collapsed, setCollapsed] = createSignal<string[]>([])
// what the list is filtered by
const [filter, setFilter] = createSignal('')
// what went wrong opening a scene, which can happen while the list isn't showing, as one named in the URL is opened on load
const [error, setError] = createSignal<string | null>(null)

/** Whether the lists show what frontbox comes with, kept in the browser */
const BUILT_IN_KEY = 'frontbox-console.resources-built-in'
const [showBuiltIn, setShowBuiltInSignal] = createSignal(readShowBuiltIn())
function readShowBuiltIn(): boolean {
  try {
    return localStorage.getItem(BUILT_IN_KEY) !== 'hidden'
  } catch {
    return true
  }
}
function setShowBuiltIn(shown: boolean) {
  setShowBuiltInSignal(shown)
  try {
    localStorage.setItem(BUILT_IN_KEY, shown ? 'shown' : 'hidden')
  } catch {
    // storage can be unavailable (private windows); the toggle still works for this session
  }
}

/** Whether an item is only what frontbox comes with, which the lists can leave out. One a file replaces is the file. */
const onlyBuiltIn = (item: Item) => item.built_in && !item.replaced

/** The scenes opened most recently, newest first, kept in the browser */
const RECENT_KEY = 'frontbox-console.recent-scenes'
const RECENT_COUNT = 10
const [recent, setRecentSignal] = createSignal<string[]>(readRecent())
function readRecent(): string[] {
  try {
    const stored = JSON.parse(localStorage.getItem(RECENT_KEY) ?? '[]')
    return Array.isArray(stored) ? stored.filter((name) => typeof name === 'string').slice(0, RECENT_COUNT) : []
  } catch {
    return []
  }
}
function setRecent(update: (names: string[]) => string[]) {
  const names = update(recent()).slice(0, RECENT_COUNT)
  setRecentSignal(names)
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(names))
  } catch {
    // storage can be unavailable (private windows); the list still works for this session
  }
}
const addRecent = (name: string) => setRecent((names) => [name, ...names.filter((other) => other !== name)])
const renameRecent = (old: string, name: string) => setRecent((names) => names.map((other) => (other === old ? name : other)))
const removeRecent = (name: string) => setRecent((names) => names.filter((other) => other !== name))

const LIST_HASH = '#resources'
const SCENE_HASH = `${LIST_HASH}/scenes/`
const sceneHash = (name: string) => SCENE_HASH + name.split('/').map(encodeURIComponent).join('/')
/** The scene the URL names, or `null` for the list */
const hashScene = () => (location.hash.startsWith(SCENE_HASH) ? decodeURIComponent(location.hash.slice(SCENE_HASH.length)) : null)

/**
 * Everything in the app's resources, by kind, and the scene editor when a scene is open. The open scene is named in the
 * URL, so a reload opens it again and Back goes to the list. Its history entry says whether it was opened from the list,
 * which leaving it then goes back to.
 */
export default function ResourcesTab() {
  const [open, setOpen] = createSignal<OpenScene | null>(null)
  // kept apart from `open`, as a save as changes it without opening the scene again
  let openName: string | null = null
  let mayLeave = () => true

  const show = (scene: OpenScene | null) => {
    openName = scene?.name ?? null
    if (scene) addRecent(scene.name)
    setOpen(scene)
  }

  const openFromList = (scene: OpenScene) => {
    history.pushState({ fromList: true }, '', sceneHash(scene.name))
    show(scene)
  }

  const close = () => {
    show(null)
    // a scene saved under a new name, or one just made, is in the list from here on
    refreshResources()
    if (history.state?.fromList) history.back()
    else history.replaceState(null, '', LIST_HASH)
  }

  /** Shows what the URL names, unless there are unsaved changes to ask about first */
  const follow = async () => {
    if (location.hash !== LIST_HASH && !location.hash.startsWith(SCENE_HASH)) return
    const name = hashScene()
    if (name === openName) return
    if (openName !== null && !mayLeave()) {
      // the entry under this one is the list, as this is only reached by leaving
      history.pushState({ fromList: true }, '', sceneHash(openName))
      return
    }
    show(null)
    if (name === null) return
    try {
      const source = await readContentScene(name)
      if (hashScene() === name) show({ name, source })
    } catch (err) {
      setError(message(err))
      history.replaceState(null, '', LIST_HASH)
    }
  }

  follow()
  window.addEventListener('hashchange', follow)
  onCleanup(() => window.removeEventListener('hashchange', follow))

  return (
    <Show when={open()} keyed fallback={<ResourceList onOpen={openFromList} />}>
      {(scene) => (
        <SceneEditor
          name={scene.name}
          source={scene.source}
          onClose={close}
          onRename={(name) => {
            openName = name
            addRecent(name)
            history.replaceState(history.state, '', sceneHash(name))
          }}
          onLeaving={(check) => (mayLeave = check)}
        />
      )}
    </Show>
  )
}

/** A scene, with its file as it was opened */
type OpenScene = { name: string; source: string }

/**
 * The kinds down the left, and the one chosen in a frame: its list in a sidebar, and what's selected in it beside that,
 * with what can be done to it in a toolbar along the top. The first item is selected until another is.
 */
function ResourceList(props: { onOpen: (scene: OpenScene) => void }) {
  const [renaming, setRenaming] = createSignal<string | null>(null)
  const [deleting, setDeleting] = createSignal<{ kind: Kind; name: string } | null>(null)
  // a file being moved or renamed, other than a scene, which has a dialog of its own
  const [moving, setMoving] = createSignal<string | null>(null)
  const [adding, setAdding] = createSignal(false)

  const about = () => kindInfo(kind())
  const items = createMemo(() => itemsOf(resources(), kind()))
  const hasBuiltIn = () => items().some(onlyBuiltIn)
  // what the list has, before it's filtered by name: everything, or all but what's built in
  const listed = createMemo(() => (showBuiltIn() ? items() : items().filter((item) => !onlyBuiltIn(item))))
  const itemOf = (key: string) => listed().find((item) => item.key === key)
  const shown = () => {
    const key = selected()[kind()]
    return key === undefined ? undefined : itemOf(key)
  }

  // every word typed has to be somewhere in the item's path, in any order
  const words = () => filter().trim().toLowerCase().split(/\s+/).filter(Boolean)
  const matching = createMemo(() => {
    const terms = words()
    return listed().filter(({ name }) => terms.every((term) => name.toLowerCase().includes(term)))
  })
  const tree = createMemo(() => resourceTree(matching()))
  const collection = createMemo(() =>
    createTreeCollection<ResourceNode>({
      nodeToValue: (node) => node.id,
      nodeToString: (node) => node.label,
      rootNode: { id: '/', label: '', children: tree() },
    }),
  )
  const folders = () => tree().flatMap(folderIds)
  const filtering = () => words().length > 0
  // the scenes the list has, so a recent one no longer there, or a built-in one that's hidden, is left out
  const sceneNames = () => (kind() === 'scenes' ? listed().map(({ name }) => name) : [])
  const recentScenes = () => recent().filter((name) => sceneNames().includes(name)).slice(0, RECENT_SHOWN)

  // runs again on a reconnect, as the machine may not have been up the first time
  createEffect(() => {
    if (machine.connection === 'connected') refreshResources()
  })

  const choose = (key: string) => setSelected((all) => ({ ...all, [kind()]: key }))

  // the first item in the list is shown while nothing else is, as an empty page says nothing
  createEffect(() => {
    if (shown()) return
    const first = firstItem(tree())
    if (first) choose(first)
  })

  const openScene = async (name: string) => {
    setError(null)
    try {
      props.onOpen({ name, source: await readContentScene(name) })
    } catch (err) {
      setError(message(err))
    }
  }

  /** Copies the file as it's written, comments and all. The list is scanned again either way, as a failed delete leaves both. */
  const rename = async (name: string) => {
    const old = renaming()
    if (old === null || name === old) return
    try {
      await addContentScene(name, { Ron: await readContentScene(old) })
      await deleteContentScene(old)
      renameRecent(old, name)
      choose(name)
    } finally {
      await Promise.all([refreshResources(), refreshContentScenes()])
    }
  }

  const remove = async () => {
    const target = deleting()
    setDeleting(null)
    if (target === null) return
    setError(null)
    try {
      if (target.kind === 'scenes') {
        await deleteContentScene(target.name)
        removeRecent(target.name)
      } else if (isFileKind(target.kind)) {
        await deleteResourceFile(target.kind, target.name)
      }
    } catch (err) {
      setError(message(err))
    }
    await Promise.all([refreshResources(), REFRESH[target.kind]?.()])
  }

  /** Moves the file being moved, and shows it where it went */
  const move = async (to: string) => {
    const from = moving()
    const each = kind()
    if (from === null || !isFileKind(each)) return
    try {
      await moveResourceFile(each, from, to)
      choose(to)
    } finally {
      await Promise.all([refreshResources(), REFRESH[each]?.()])
    }
  }

  /** The folders already holding files of the kind shown, for adding more to */
  const fileFolders = () => [...new Set(items().filter(isFile).flatMap(({ name }) => (name.includes('/') ? [name.slice(0, name.lastIndexOf('/'))] : [])))]

  const added = async (name: string) => {
    await Promise.all([refreshResources(), REFRESH[kind()]?.()])
    choose(name)
  }

  const chooseKind = (next: Kind) => {
    setKind(next)
    setFilter('')
  }

  /** What can be made of a kind, in the toolbar whatever's selected */
  const create = () => {
    if (kind() === 'scenes') return <NewScene onAdded={props.onOpen} />
    if (kind() === 'fonts') return <AddFontButton onAdded={added} />
    if (kind() === 'sounds' || kind() === 'music') {
      return (
        <button type="button" class="resource-button" aria-haspopup="dialog" onClick={() => setAdding(true)}>
          <icons.Plus aria-hidden="true" /> {kind() === 'music' ? 'Add music' : 'Add sounds'}
        </button>
      )
    }
    return undefined
  }

  return (
    <div class="resource-page">
      <nav class="resource-kinds" aria-label="Kinds of resource">
        <h2>Resources</h2>
        <For each={KINDS}>
          {(each) => (
            <button type="button" class="resource-kind" aria-current={kind() === each.kind ? 'page' : undefined} onClick={() => chooseKind(each.kind)}>
              <span>{each.label}</span>
              <span class="resource-kind-count">{itemsOf(resources(), each.kind).length}</span>
            </button>
          )}
        </For>
      </nav>
      <div class="resource-panel">
        {/* a game has one palette, so it's shown with the others there are to try rather than listed */}
        <Show
          when={kind() === 'palettes'}
          fallback={
            <div class="resource-columns">
              <aside class="resource-side">
                <div class="resource-side-bar">
                  <h3 class="pane-title">{about().label}</h3>
                  <span class="resource-kind-count" title={listed().length < items().length ? `${items().length - listed().length} built in not shown` : undefined}>
                    {listed().length < items().length ? `${listed().length} of ${items().length}` : items().length}
                  </span>
                </div>
                <Show when={items().length > 0}>
                  <div class="resource-filter">
                    <input
                      class="filter-input"
                      type="search"
                      placeholder="Filter by name"
                      aria-label={`Filter ${about().label.toLowerCase()} by name`}
                      autocomplete="off"
                      spellcheck={false}
                      value={filter()}
                      onInput={(e) => setFilter(e.currentTarget.value)}
                    />
                    {/* while filtering, every folder is open so that each match shows */}
                    <button type="button" class="scene-icon-button" aria-label="Expand all" title="Expand all" disabled={filtering() || !folders().some((id) => collapsed().includes(id))} onClick={() => setCollapsed([])}>
                      <icons.ChevronsUpDown aria-hidden="true" />
                    </button>
                    <button type="button" class="scene-icon-button" aria-label="Collapse all" title="Collapse all" disabled={filtering() || folders().every((id) => collapsed().includes(id))} onClick={() => setCollapsed(folders())}>
                      <icons.ChevronsDownUp aria-hidden="true" />
                    </button>
                    <Show when={hasBuiltIn()}>
                      <button
                        type="button"
                        class="scene-icon-button resource-built-in-toggle"
                        classList={{ active: showBuiltIn() }}
                        aria-pressed={showBuiltIn()}
                        aria-label="Show what's built in"
                        title={showBuiltIn() ? "Showing what frontbox comes with. Click to hide it." : "Hiding what frontbox comes with. Click to show it."}
                        onClick={() => setShowBuiltIn(!showBuiltIn())}
                      >
                        <icons.Package aria-hidden="true" />
                      </button>
                    </Show>
                  </div>
                </Show>
                <Show when={kind() === 'scenes' && recentScenes().length > 0 && !filtering()}>
                  <section class="resource-recent" aria-label="Opened recently">
                    <h4 class="resource-recent-title">Recent</h4>
                    <For each={recentScenes()}>
                      {(name) => (
                        <button type="button" classList={{ active: selected().scenes === name }} title={`${name}. Double-click to edit.`} onClick={() => choose(name)} onDblClick={() => openScene(name)}>
                          <icons.Clock aria-hidden="true" />
                          <span>{name.split('/').pop()}</span>
                        </button>
                      )}
                    </For>
                  </section>
                </Show>
                <Show when={!resourcesFailed() && items().length === 0}>
                  <p class="resource-hint">No {about().label.toLowerCase()}.</p>
                </Show>
                <Show when={items().length > 0 && matching().length === 0}>
                  <p class="resource-hint">{filtering() ? `Nothing matches "${filter().trim()}".` : `Only built-in ${about().label.toLowerCase()}, which are hidden.`}</p>
                </Show>
                <Show when={matching().length > 0}>
                  <TreeView.Root
                    class="scene-tree resource-tree"
                    collection={collection()}
                    selectionMode="single"
                    selectedValue={[selected()[kind()] ?? '']}
                    onSelectionChange={(details) => {
                      const key = details.selectedValue[0]
                      if (key !== undefined && itemOf(key)) choose(key)
                    }}
                    // while filtering, every folder is open so that each match shows
                    expandedValue={filtering() ? folders() : folders().filter((id) => !collapsed().includes(id))}
                    onExpandedChange={(details) => {
                      if (!filtering()) setCollapsed(folders().filter((id) => !details.expandedValue.includes(id)))
                    }}
                  >
                    <TreeView.Tree>
                      <For each={tree()}>{(node, index) => <ResourceTreeNode node={node} indexPath={[index()]} kind={kind()} onOpenScene={openScene} />}</For>
                    </TreeView.Tree>
                  </TreeView.Root>
                </Show>
              </aside>
              <div class="resource-main">
                <Show when={error()}>{(text) => <p class="resource-error">{text()}</p>}</Show>
                <Show when={resourcesFailed()}>
                  <p class="resource-error">Couldn't read the machine's resources.</p>
                </Show>
                <Show
                  when={shown()}
                  keyed
                  fallback={
                    <>
                      <Show when={create()}>
                        <div class="resource-toolbar">{create()}</div>
                      </Show>
                      <header class="resource-header">
                        <div class="resource-heading">
                          <h2>{about().label}</h2>
                          <p class="resource-meta">{about().about}</p>
                        </div>
                      </header>
                    </>
                  }
                >
                  {(item) => (
                    <ResourcePreview
                      kind={kind()}
                      item={item}
                      create={create()}
                      onEdit={kind() === 'scenes' ? () => openScene(item.name) : undefined}
                      onRename={kind() === 'scenes' ? () => setRenaming(item.name) : isFileKind(kind()) ? () => setMoving(item.name) : undefined}
                      onDelete={() => setDeleting({ kind: kind(), name: item.name })}
                    />
                  )}
                </Show>
              </div>
            </div>
          }
        >
          <PalettePanel />
        </Show>
      </div>
      <MoveDialog name={moving()} along={kind() === 'music' ? 'settings and analysis' : kind() === 'fonts' ? 'credit' : undefined} onClose={() => setMoving(null)} onMove={move} />
      <Show when={kind() === 'sounds' || kind() === 'music'}>
        <AddFilesDialog
          kind={kind() as 'sounds' | 'music'}
          folders={fileFolders()}
          open={adding()}
          onClose={() => setAdding(false)}
          onAdded={async (names) => {
            await Promise.all([refreshResources(), REFRESH[kind()]?.()])
            choose(names[names.length - 1])
          }}
        />
      </Show>
      <SceneNameDialog open={renaming() !== null} title="Rename scene" action="Rename" acting="Renaming…" name={renaming() ?? ''} onClose={() => setRenaming(null)} onName={rename} />
      <ConfirmDialog
        open={deleting() !== null}
        title={`Delete this ${deleting() ? kindInfo(deleting()!.kind).one : 'file'}?`}
        description={`${deleting()?.name} will be removed from the machine's content folder${deleting()?.kind === 'music' ? ', with its settings' : ''}. This can't be undone.`}
        cancel="Cancel"
        action="Delete"
        onCancel={() => setDeleting(null)}
        onConfirm={remove}
      />
    </div>
  )
}

/**
 * A folder and what's in it, or an item, tagged when it's built in or from the app's code. A generator shows which sort
 * it is, and a scene opens in the editor on a double-click.
 */
function ResourceTreeNode(props: { node: ResourceNode; indexPath: number[]; kind: Kind; onOpenScene: (name: string) => void }) {
  const item = () => props.node.item
  const tag = () => {
    const known = item()
    return known ? sourceTag(props.kind, known) : null
  }
  return (
    <TreeView.NodeProvider node={props.node} indexPath={props.indexPath}>
      <Show
        when={props.node.children}
        fallback={
          <TreeView.Item title={item()?.name} onDblClick={() => props.kind === 'scenes' && item() && props.onOpenScene(item()!.name)}>
            <Show when={item()?.generator}>
              {(sort) => (
                <span class="resource-tree-icon" title={sort() === 'shape' ? 'Shape generator' : 'Image generator'}>
                  {sort() === 'shape' ? <icons.Spline aria-hidden="true" /> : <icons.ImageIcon aria-hidden="true" />}
                </span>
              )}
            </Show>
            <TreeView.ItemText>{props.node.label}</TreeView.ItemText>
            <Show when={tag()}>
              <span class="resource-tag" title={sourceTitle(item()!)}>
                {tag()}
              </span>
            </Show>
          </TreeView.Item>
        }
      >
        {(children) => (
          <TreeView.Branch>
            <TreeView.BranchControl>
              <TreeView.BranchIndicator>›</TreeView.BranchIndicator>
              <TreeView.BranchText>{props.node.label}</TreeView.BranchText>
            </TreeView.BranchControl>
            <TreeView.BranchContent>
              <TreeView.BranchIndentGuide />
              <For each={children()}>{(child, index) => <ResourceTreeNode node={child} indexPath={[...props.indexPath, index()]} kind={props.kind} onOpenScene={props.onOpenScene} />}</For>
            </TreeView.BranchContent>
          </TreeView.Branch>
        )}
      </Show>
    </TreeView.NodeProvider>
  )
}

/** Asks for a name and adds an empty scene by it, so that what's being edited always has a file to save to */
function NewScene(props: { onAdded: (scene: OpenScene) => void }) {
  const add = async (name: string) => {
    props.onAdded({
      name,
      source: await addContentScene(name, { Ron: EMPTY_SCENE }),
    })
  }

  return <SceneNameButton class="resource-button" label="+ New scene" title="New scene" action="Create" acting="Creating…" onName={add} />
}

/** A folder has children, and an item has none and is one of the kind's. An item's id is its key, and a folder's its path. */
type ResourceNode = { id: string; label: string; item?: Item; children?: ResourceNode[] }

/** The folders an item's path goes through become nodes, each listing its folders before its items */
function resourceTree(items: Item[]): ResourceNode[] {
  const root: ResourceNode[] = []
  for (const item of items) {
    const parts = item.name.split('/')
    const file = parts.pop() ?? item.name
    let level = root
    parts.forEach((part, depth) => {
      const id = parts.slice(0, depth + 1).join('/')
      let folder = level.find((node) => node.id === id)
      if (!folder) {
        folder = { id, label: part, children: [] }
        level.push(folder)
      }
      level = folder.children ?? []
    })
    level.push({ id: item.key, label: file, item })
  }
  return sortNodes(root)
}

function sortNodes(nodes: ResourceNode[]): ResourceNode[] {
  nodes.forEach((node) => node.children && sortNodes(node.children))
  return nodes.sort((a, b) => Number(!!b.children) - Number(!!a.children) || a.label.localeCompare(b.label))
}

function folderIds(node: ResourceNode): string[] {
  return node.children ? [node.id, ...node.children.flatMap(folderIds)] : []
}

/** The key of the first item down the list, as it's shown */
function firstItem(nodes: ResourceNode[]): string | undefined {
  for (const node of nodes) {
    const found = node.children ? firstItem(node.children) : node.id
    if (found !== undefined) return found
  }
  return undefined
}
