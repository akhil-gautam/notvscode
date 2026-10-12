//! The panes of a view container (VS Code's `ViewPaneContainer` over a `SplitView`): each has a
//! 22 px header and a body, a collapsed pane shows only its header, and the height left is
//! shared among the expanded panes by their weights. The Explorer container's panes are
//! Folders, Outline and Timeline (Open Editors keeps the section it has above them).
use crate::layout as l;
use std::collections::HashMap;

/// The Explorer container (`workbench.view.explorer`).
pub const EXPLORER: &str = "workbench.view.explorer";
pub const FOLDERS: &str = "workbench.explorer.fileView";
pub const OUTLINE: &str = "outline";
pub const TIMELINE: &str = "timeline";

/// `Pane.minimumBodySize` of a vertical pane (`wb.js`: the `Pane` constructor's default).
pub const MIN_BODY: f32 = 120.;

/// What a pane is registered with (`IViewDescriptor`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub order: u32,
    pub weight: u32,
    pub collapsed_by_default: bool,
    pub focus_command: &'static str,
}

/// A pane's height in the container.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneBox {
    pub id: &'static str,
    pub header: f32,
    pub body: f32,
}

#[derive(Clone, Debug)]
struct State {
    spec: PaneSpec,
    collapsed: bool,
    hidden: bool,
    /// A body height the user dragged the pane to; wins over the weights.
    size: Option<f32>,
}

#[derive(Default, Debug)]
pub struct Panes {
    containers: HashMap<&'static str, Vec<State>>,
}

impl Panes {
    /// Add a pane; the container keeps them by `order`, then in registration order.
    pub fn register(&mut self, container: &'static str, spec: PaneSpec) {
        let panes = self.containers.entry(container).or_default();
        if panes.iter().any(|p| p.spec.id == spec.id) {
            return;
        }
        let at = panes.partition_point(|p| p.spec.order <= spec.order);
        panes.insert(
            at,
            State {
                collapsed: spec.collapsed_by_default,
                spec,
                hidden: false,
                size: None,
            },
        );
    }

    fn state(&self, id: &str) -> Option<&State> {
        self.containers.values().flatten().find(|p| p.spec.id == id)
    }

    fn state_mut(&mut self, id: &str) -> Option<&mut State> {
        self.containers
            .values_mut()
            .flatten()
            .find(|p| p.spec.id == id)
    }

    pub fn spec(&self, id: &str) -> Option<&PaneSpec> {
        self.state(id).map(|p| &p.spec)
    }

    pub fn toggle(&mut self, id: &str) {
        if let Some(p) = self.state_mut(id) {
            p.collapsed = !p.collapsed;
            p.size = None;
        }
    }

    pub fn is_collapsed(&self, id: &str) -> bool {
        self.state(id).is_some_and(|p| p.collapsed)
    }

    pub fn set_collapsed(&mut self, id: &str, collapsed: bool) {
        if let Some(p) = self.state_mut(id) {
            p.collapsed = collapsed;
        }
    }

    pub fn is_visible(&self, id: &str) -> bool {
        self.state(id).is_some_and(|p| !p.hidden)
    }

    pub fn set_visible(&mut self, id: &str, visible: bool) {
        if let Some(p) = self.state_mut(id) {
            p.hidden = !visible;
        }
    }

    /// The user dragged a pane's edge: its body keeps this height (at least the minimum).
    pub fn set_size(&mut self, id: &str, body: Option<f32>) {
        if let Some(p) = self.state_mut(id) {
            p.size = body.map(|b| b.max(MIN_BODY));
        }
    }

    /// The ids of the container's visible panes, in order.
    pub fn visible(&self, container: &str) -> Vec<&'static str> {
        self.containers
            .get(container)
            .into_iter()
            .flatten()
            .filter(|p| !p.hidden)
            .map(|p| p.spec.id)
            .collect()
    }

    /// The collapsed panes' ids that differ from their default (what is persisted).
    pub fn collapsed_overrides(&self) -> Vec<(&'static str, bool)> {
        self.containers
            .values()
            .flatten()
            .filter(|p| p.collapsed != p.spec.collapsed_by_default)
            .map(|p| (p.spec.id, p.collapsed))
            .collect()
    }

    /// Heights for the container's visible panes within `total_height`: a header each (22), a
    /// collapsed pane no body, and the rest divided among the expanded panes by weight, each
    /// at least [`MIN_BODY`]; panes the user sized keep their size. When there is not room
    /// for the minimums the last expanded panes shrink, down to 0, never below.
    pub fn layout(&self, container: &'static str, total_height: f32) -> Vec<PaneBox> {
        let panes: Vec<&State> = self
            .containers
            .get(container)
            .into_iter()
            .flatten()
            .filter(|p| !p.hidden)
            .collect();
        let header = l::PANE_HEADER_HEIGHT;
        let free = (total_height - header * panes.len() as f32).max(0.);
        let mut body = vec![0f32; panes.len()];
        // Pinned by the user first, then the weights over what is left, with the minimums
        // fixed one round at a time (a pane whose share is below its minimum takes it).
        let mut open: Vec<usize> = Vec::new();
        let mut left = free;
        for (i, p) in panes.iter().enumerate() {
            if p.collapsed {
                continue;
            }
            match p.size {
                Some(size) => {
                    body[i] = size;
                    left -= size;
                }
                None => open.push(i),
            }
        }
        let mut flexible = open.clone();
        loop {
            let weights: f32 = flexible.iter().map(|&i| panes[i].spec.weight as f32).sum();
            if flexible.is_empty() || weights <= 0. {
                break;
            }
            let below: Vec<usize> = flexible
                .iter()
                .copied()
                .filter(|&i| left * panes[i].spec.weight as f32 / weights < MIN_BODY)
                .collect();
            if below.is_empty() {
                for &i in &flexible {
                    body[i] = left * panes[i].spec.weight as f32 / weights;
                }
                break;
            }
            for &i in &below {
                body[i] = MIN_BODY;
                left -= MIN_BODY;
            }
            flexible.retain(|i| !below.contains(i));
        }
        // Not enough room: the last expanded panes give up their bodies.
        let mut over = body.iter().sum::<f32>() - free;
        for b in body.iter_mut().rev() {
            if over <= 0. {
                break;
            }
            let take = over.min(*b);
            *b -= take;
            over -= take;
        }
        panes
            .iter()
            .zip(body)
            .map(|(p, body)| PaneBox {
                id: p.spec.id,
                header,
                body: body.max(0.),
            })
            .collect()
    }
}

/// The specs the Explorer container starts with: Folders, then Outline and Timeline (collapsed,
/// weight 30, order 2: `wb.js` view registrations).
pub fn register_explorer_panes(panes: &mut Panes) {
    panes.register(
        EXPLORER,
        PaneSpec {
            id: FOLDERS,
            title: "Folders",
            order: 1,
            // The Folders descriptor has no weight; `computeInitialSizes` uses `weight||20`.
            weight: 20,
            collapsed_by_default: false,
            focus_command: "workbench.explorer.fileView.focus",
        },
    );
    panes.register(
        EXPLORER,
        PaneSpec {
            id: OUTLINE,
            title: "Outline",
            order: 2,
            weight: 30,
            collapsed_by_default: true,
            focus_command: "outline.focus",
        },
    );
    panes.register(
        EXPLORER,
        PaneSpec {
            id: TIMELINE,
            title: "Timeline",
            order: 2,
            weight: 30,
            collapsed_by_default: true,
            focus_command: "timeline.focus",
        },
    );
}
