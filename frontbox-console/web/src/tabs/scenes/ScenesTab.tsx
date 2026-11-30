import { createTreeCollection, TreeView } from '@ark-ui/solid/tree-view'
import { createEffect, createMemo, createSignal, For, onCleanup, Show } from 'solid-js'
import * as icons from '../../components/icons'
import { machine } from '../../state/console'
import { addContentScene, contentScenes, contentScenesFailed, deleteContentScene, readContentScene, refreshContentScenes } from '../../state/contentScenes'
import ConfirmDialog from './ConfirmDialog'
import SceneEditor from './SceneEditor'
import SceneNameDialog, { SceneNameButton } from './SceneNameDialog'
import './ScenesTab.css'

/** A new scene, which has no layers until they're added in the editor */
const EMPTY_SCENE = `Scene(
  version: 2,
  layers: [],
)
`

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

// Tracks what's collapsed rather than what's expanded, so new folders start open. Outlives the list, which is gone while a scene is open.
const [collapsed, setCollapsed] = createSignal<string[]>([])
// what the list is filtered by, kept for coming back to the list after a scene
const [filter, setFilter] = createSignal('')
// what went wrong opening a scene, which can happen while the list isn't showing, as one named in the URL is opened on load
const [error, setError] = createSignal<string | null>(null)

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

const LIST_HASH = '#scenes'
const SCENE_HASH = `${LIST_HASH}/`
const sceneHash = (name: string) => SCENE_HASH + name.split('/').map(encodeURIComponent).join('/')
/** The scene the URL names, or `null` for the list */
const hashScene = () => (location.hash.startsWith(SCENE_HASH) ? decodeURIComponent(location.hash.slice(SCENE_HASH.length)) : null)

/**
 * The scenes in the machine's content folder, and the editor when one is open. The open scene is named in the URL, so a
 * reload opens it again and Back goes to the list. Its history entry says whether it was opened from the list, which
 * leaving it then goes back to.
 */
export default function ScenesTab() {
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
    <Show when={open()} keyed fallback={<SceneList onOpen={openFromList} />}>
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

function SceneList(props: { onOpen: (scene: OpenScene) => void }) {
  const [renaming, setRenaming] = createSignal<string | null>(null)
  const [deleting, setDeleting] = createSignal<string | null>(null)

  // every word typed has to be somewhere in the scene's path, in any order
  const words = () => filter().trim().toLowerCase().split(/\s+/).filter(Boolean)
  const matching = createMemo(() => {
    const terms = words()
    return contentScenes().filter((name) => terms.every((term) => name.toLowerCase().includes(term)))
  })
  const tree = createMemo(() => sceneTree(matching()))
  const collection = createMemo(() =>
    createTreeCollection<SceneNode>({
      nodeToValue: (node) => node.id,
      nodeToString: (node) => node.label,
      rootNode: { id: '/', label: '', children: tree() },
    }),
  )
  const folders = () => tree().flatMap(folderIds)
  const filtering = () => words().length > 0
  // leaves out any no longer in the content folder, once it's been read
  const recentScenes = () => (contentScenes().length > 0 ? recent().filter((name) => contentScenes().includes(name)) : recent())

  // runs again on a reconnect, as the machine may not have been up the first time
  createEffect(() => {
    if (machine.connection === 'connected') refreshContentScenes()
  })

  const open = async (name: string) => {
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
    } finally {
      await refreshContentScenes()
    }
  }

  const remove = async () => {
    const name = deleting()
    setDeleting(null)
    if (name === null) return
    setError(null)
    try {
      await deleteContentScene(name)
      removeRecent(name)
    } catch (err) {
      setError(message(err))
    }
    await refreshContentScenes()
  }

  return (
    <div class="scene-list">
      <header>
        <h2>Scenes</h2>
        <NewScene onAdded={props.onOpen} />
      </header>
      <div class="scene-list-columns">
        <div class="scene-list-main">
          <Show when={contentScenes().length > 0}>
            <div class="scene-list-tools">
              <input
                class="filter-input"
                type="search"
                placeholder="Filter by name"
                aria-label="Filter scenes by name"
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
            </div>
          </Show>
          <Show when={error()}>{(text) => <p class="scene-note scene-note-warn">{text()}</p>}</Show>
          <Show when={contentScenesFailed()}>
            <p class="scene-note scene-note-warn">Couldn't read the machine's content folder</p>
          </Show>
          <Show when={!contentScenesFailed() && contentScenes().length === 0}>
            <p class="scene-note">No scenes in the machine's content folder</p>
          </Show>
          <Show when={contentScenes().length > 0 && matching().length === 0}>
            <p class="scene-note">Nothing matches "{filter().trim()}"</p>
          </Show>
          <Show when={matching().length > 0}>
            {/* Nothing stays selected, so that choosing a scene is what opens it, by mouse or by keyboard, every time */}
            <TreeView.Root
              class="scene-tree"
              collection={collection()}
              selectionMode="single"
              selectedValue={[]}
              onSelectionChange={(details) => {
                const name = details.selectedValue[0]
                if (name !== undefined && contentScenes().includes(name)) open(name)
              }}
              // while filtering, every folder is open so that each match shows
              expandedValue={filtering() ? folders() : folders().filter((id) => !collapsed().includes(id))}
              onExpandedChange={(details) => {
                if (!filtering()) setCollapsed(folders().filter((id) => !details.expandedValue.includes(id)))
              }}
            >
              <TreeView.Tree>
                <For each={tree()}>{(node, index) => <SceneTreeNode node={node} indexPath={[index()]} onRename={setRenaming} onDelete={setDeleting} />}</For>
              </TreeView.Tree>
            </TreeView.Root>
          </Show>
        </div>
        <aside class="scene-list-side">
          <p class="scene-list-about">
            A scene is a set of layers (text, shapes, images, effects) on one timeline, each drawn on a display or on the playfield's lights. The game plays a scene by its name, which is its path in
            the machine's content folder.
          </p>
          <section class="scene-recent" aria-labelledby="scene-recent-heading">
            <h3 id="scene-recent-heading">Recent</h3>
            <Show when={recentScenes().length > 0} fallback={<p class="scene-note">Scenes you open show here</p>}>
              <ul>
                <For each={recentScenes()}>
                  {(name) => (
                    <li>
                      <button type="button" title={name} onClick={() => open(name)}>
                        <span class="scene-recent-name">{name.split('/').pop()}</span>
                        <Show when={name.includes('/')}>
                          <span class="scene-recent-folder">{name.slice(0, name.lastIndexOf('/'))}</span>
                        </Show>
                      </button>
                    </li>
                  )}
                </For>
              </ul>
            </Show>
          </section>
        </aside>
      </div>
      {/* These stay outside of the tree, as events from a portal still bubble through it and would reach the row */}
      <SceneNameDialog open={renaming() !== null} title="Rename scene" action="Rename" acting="Renaming…" name={renaming() ?? ''} onClose={() => setRenaming(null)} onName={rename} />
      <ConfirmDialog
        open={deleting() !== null}
        title="Delete this scene?"
        description={`${deleting()} will be removed from the machine's content folder. This can't be undone.`}
        cancel="Cancel"
        action="Delete"
        onCancel={() => setDeleting(null)}
        onConfirm={remove}
      />
    </div>
  )
}

/** A folder and what's in it, or a scene, whose buttons show while it's hovered */
function SceneTreeNode(props: { node: SceneNode; indexPath: number[]; onRename: (name: string) => void; onDelete: (name: string) => void }) {
  return (
    <TreeView.NodeProvider node={props.node} indexPath={props.indexPath}>
      <Show
        when={props.node.children}
        fallback={
          <TreeView.Item title={props.node.id}>
            <TreeView.ItemText>{props.node.label}</TreeView.ItemText>
            {/* A row takes any click or key from inside it as choosing the scene */}
            <span class="scene-tree-actions" onClick={stopPropagation} onKeyDown={stopPropagation}>
              <button type="button" class="scene-button" title="Rename" aria-label={`Rename ${props.node.id}`} onClick={() => props.onRename(props.node.id)}>
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path d="M11 2.5 13.5 5l-8 8H3v-2.5zM9.25 4.25l2.5 2.5" />
                </svg>
              </button>
              <button type="button" class="scene-button" title="Delete" aria-label={`Delete ${props.node.id}`} onClick={() => props.onDelete(props.node.id)}>
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path d="M2.5 4.5h11M6 4.5v-2h4v2M4 4.5l.75 9h6.5l.75-9M6.75 7v4M9.25 7v4" />
                </svg>
              </button>
            </span>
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
              <For each={children()}>{(child, index) => <SceneTreeNode node={child} indexPath={[...props.indexPath, index()]} onRename={props.onRename} onDelete={props.onDelete} />}</For>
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

  return <SceneNameButton class="scene-new-button" label="+ New" title="New scene" action="Create" acting="Creating…" onName={add} />
}

/** A folder has children, and a scene has none. A scene's id is its name, and a folder's is its path. */
type SceneNode = { id: string; label: string; children?: SceneNode[] }

/** The folders a scene's path goes through become nodes, each listing its folders before its scenes */
function sceneTree(names: string[]): SceneNode[] {
  const root: SceneNode[] = []
  for (const name of names) {
    const parts = name.split('/')
    const file = parts.pop() ?? name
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
    level.push({ id: name, label: file })
  }
  return sortNodes(root)
}

function sortNodes(nodes: SceneNode[]): SceneNode[] {
  nodes.forEach((node) => node.children && sortNodes(node.children))
  return nodes.sort((a, b) => Number(!!b.children) - Number(!!a.children) || a.label.localeCompare(b.label))
}

function folderIds(node: SceneNode): string[] {
  return node.children ? [node.id, ...node.children.flatMap(folderIds)] : []
}

function stopPropagation(e: Event) {
  e.stopPropagation()
}
