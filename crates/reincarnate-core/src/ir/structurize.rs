//! Structured control flow reconstruction.
//!
//! Turns the control flow graph of a function into a `Shape` tree of `if`,
//! `while`, `switch` and labeled blocks. Every reducible graph has one, in
//! which each block appears once; an irreducible graph is refused with
//! `CoreError::UnsupportedLowering`, as is nesting beyond `MAX_DEPTH`.
//!
//! Where a block goes follows from the edges that lead to it, back edges of
//! loops aside:
//! - A block with one such edge is written where that edge leaves, as the
//!   continuation of the block it comes from. (One exit of a loop is instead
//!   written after the loop, see [`Placement::loop_follow`].)
//! - A block with several is written after the code of its immediate dominator,
//!   which contains all of those edges. If the dominator is in a loop that the
//!   block is not in, it goes after that loop.
//!
//! An edge to a block that is written elsewhere is an exit: nothing at all if
//! that block is what follows anyway, else a `break` or `continue`, with a
//! label where the nearest loop or `switch` is not the one that is left.
//!
//! The construction is that of N. Ramsey, "Beyond Relooper: Recursive
//! Translation of Unstructured Control Flow to Structured Control Flow"
//! (ICFP 2022), but for loop exits, which it writes inside of the loop.
//!
//! The structurizer does not modify the IR.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::entity::EntityRef;
use crate::error::CoreError;
use crate::ir::ast::Label;
use crate::ir::inst::Terminator;
use crate::ir::value::Constant;
use crate::ir::{BlockId, Function, Op, ValueId};
use crate::transforms::util::branch_targets;

// -------------------------------------------------------------------------
// Shape types
// -------------------------------------------------------------------------

/// Assignment of a block argument: `dst = src` on a branch edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockArgAssign {
    pub dst: ValueId,
    pub src: ValueId,
}

/// The code for some of the values of a `switch`. What follows it is what
/// follows the `switch`.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitchCase {
    pub values: Vec<Constant>,
    pub body: Shape,
}

/// A structured control-flow shape recovered from the block-based CFG.
///
/// A shape gives all that happens at its place: the arguments of an edge are
/// an [`Shape::Assign`] of their own, and a condition is only tested, by the
/// shape after the block that computes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// The instructions of a block, and its `Return` if it ends in one.
    Block(BlockId),
    /// The block arguments of one edge, assigned all at once.
    Assign(Vec<BlockArgAssign>),
    /// Execute shapes in order.
    Seq(Vec<Shape>),
    /// `if (cond) { then } else { else_ }`
    IfElse {
        cond: ValueId,
        then_body: Box<Shape>,
        else_body: Box<Shape>,
    },
    /// `while (cond) { body }`, where the instructions of `header` compute the
    /// condition each time.
    WhileLoop {
        label: Option<Label>,
        header: BlockId,
        cond: ValueId,
        cond_negated: bool,
        body: Box<Shape>,
    },
    /// `while (true) { body }`
    Loop {
        label: Option<Label>,
        body: Box<Shape>,
    },
    /// A block that a [`Shape::Break`] with its label leaves.
    Labeled { label: Label, body: Box<Shape> },
    /// Leave the loop, `switch` or block with the label; without one the
    /// innermost loop or `switch`.
    Break(Option<Label>),
    /// Start the next iteration of the loop with the label; without one of the
    /// innermost loop.
    Continue(Option<Label>),
    /// Return from the function.
    Return(Option<ValueId>),
    /// Short-circuit OR: `phi = cond || rhs`
    /// `rhs_body` executes only when `cond` is falsy.
    LogicalOr {
        cond: ValueId,
        phi: ValueId,
        rhs_body: Box<Shape>,
        rhs: ValueId,
    },
    /// Short-circuit AND: `phi = cond && rhs`
    /// `rhs_body` executes only when `cond` is truthy.
    LogicalAnd {
        cond: ValueId,
        phi: ValueId,
        rhs_body: Box<Shape>,
        rhs: ValueId,
    },
    /// `switch (value) { case X: ...; ... default: ...; }`
    Switch {
        value: ValueId,
        cases: Vec<SwitchCase>,
        default_body: Box<Shape>,
    },
}

/// The shapes as one, without nested or needless `Seq`s.
fn seq(shapes: Vec<Shape>) -> Shape {
    let mut parts = Vec::with_capacity(shapes.len());
    for shape in shapes {
        match shape {
            Shape::Seq(inner) => parts.extend(inner),
            other => parts.push(other),
        }
    }
    if parts.len() == 1 {
        parts.remove(0)
    } else {
        Shape::Seq(parts)
    }
}

// -------------------------------------------------------------------------
// CFG helpers
// -------------------------------------------------------------------------

/// Predecessor and successor maps for a function's CFG.
pub struct Cfg {
    pub succs: HashMap<BlockId, Vec<BlockId>>,
    pub preds: HashMap<BlockId, Vec<BlockId>>,
}

pub fn build_cfg(func: &Function) -> Cfg {
    let mut succs: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
    let mut preds: HashMap<BlockId, Vec<BlockId>> = HashMap::new();

    for (block_id, _block) in func.blocks.iter() {
        succs.entry(block_id).or_default();
        preds.entry(block_id).or_default();
    }

    for (block_id, block) in func.blocks.iter() {
        for target in branch_targets(&block.terminator) {
            succs.entry(block_id).or_default().push(target);
            preds.entry(target).or_default().push(block_id);
        }
    }

    Cfg { succs, preds }
}

// -------------------------------------------------------------------------
// Dominator computation (Lengauer-Tarjan)
// -------------------------------------------------------------------------

/// Iterative path compression for the Lengauer-Tarjan union-find forest.
///
/// Updates `label` entries so each node records the vertex with minimum
/// `semi` value on its path to the forest root, and compresses ancestor
/// pointers for future lookups. `usize::MAX` in `ancestor` means "root".
fn lt_compress(v: usize, ancestor: &mut [usize], label: &mut [usize], semi: &[usize]) {
    let mut path = Vec::new();
    let mut u = v;
    while ancestor[u] != usize::MAX && ancestor[ancestor[u]] != usize::MAX {
        path.push(u);
        u = ancestor[u];
    }
    for &node in path.iter().rev() {
        let a = ancestor[node];
        if semi[label[a]] < semi[label[node]] {
            label[node] = label[a];
        }
        ancestor[node] = ancestor[a];
    }
}

/// EVAL: returns the vertex with minimum semidominator on the path from
/// `v` to the root of its tree in the forest.
fn lt_eval(v: usize, ancestor: &mut [usize], label: &mut [usize], semi: &[usize]) -> usize {
    if ancestor[v] == usize::MAX {
        return v;
    }
    lt_compress(v, ancestor, label, semi);
    label[v]
}

/// Lengauer-Tarjan dominator tree computation.
///
/// Nearly linear time with path compression. Works for any CFG given as
/// predecessor/successor maps. Used for both dominator and post-dominator
/// computation.
///
/// We use Lengauer-Tarjan (nearly O(n)) instead of Cooper-Harvey-Kennedy
/// (O(n²) in practice with repeated RPO walks) because some decompiled
/// functions produce large CFGs where CHK's quadratic behaviour becomes
/// a bottleneck.
pub fn compute_dominators_lt(
    entry: BlockId,
    preds: &HashMap<BlockId, Vec<BlockId>>,
    succs: &HashMap<BlockId, Vec<BlockId>>,
) -> HashMap<BlockId, BlockId> {
    // Phase 1: Iterative DFS numbering (avoids stack overflow on large functions).
    let mut dfnum: HashMap<BlockId, usize> = HashMap::new();
    let mut vertex: Vec<BlockId> = Vec::new();
    let mut dfs_parent: Vec<usize> = Vec::new();

    let mut stack: Vec<(BlockId, usize)> = vec![(entry, usize::MAX)];
    while let Some((block, parent_df)) = stack.pop() {
        if dfnum.contains_key(&block) {
            continue;
        }
        let df = vertex.len();
        dfnum.insert(block, df);
        vertex.push(block);
        dfs_parent.push(parent_df);

        if let Some(s) = succs.get(&block) {
            for &succ in s.iter().rev() {
                if !dfnum.contains_key(&succ) {
                    stack.push((succ, df));
                }
            }
        }
    }

    let n = vertex.len();
    if n <= 1 {
        let mut idom = HashMap::new();
        idom.insert(entry, entry);
        return idom;
    }

    // Phase 2: Compute semidominators and immediate dominators.
    let mut semi: Vec<usize> = (0..n).collect();
    let mut idom_idx: Vec<usize> = vec![0; n];
    let mut ancestor: Vec<usize> = vec![usize::MAX; n];
    let mut label: Vec<usize> = (0..n).collect();
    let mut bucket: Vec<Vec<usize>> = vec![Vec::new(); n];

    for i in (1..n).rev() {
        let w = vertex[i];
        let p = dfs_parent[i];

        if let Some(w_preds) = preds.get(&w) {
            for &v in w_preds {
                if let Some(&v_df) = dfnum.get(&v) {
                    let u = lt_eval(v_df, &mut ancestor, &mut label, &semi);
                    if semi[u] < semi[i] {
                        semi[i] = semi[u];
                    }
                }
            }
        }

        bucket[semi[i]].push(i);
        ancestor[i] = p;

        for v in std::mem::take(&mut bucket[p]) {
            let u = lt_eval(v, &mut ancestor, &mut label, &semi);
            idom_idx[v] = if semi[u] < semi[v] { u } else { p };
        }
    }

    // Phase 3: Adjust immediate dominators.
    for i in 1..n {
        if idom_idx[i] != semi[i] {
            idom_idx[i] = idom_idx[idom_idx[i]];
        }
    }

    let mut result = HashMap::with_capacity(n);
    result.insert(entry, entry);
    for i in 1..n {
        result.insert(vertex[i], vertex[idom_idx[i]]);
    }
    result
}
/// Check if `a` dominates `b`.
pub fn dominates(a: BlockId, b: BlockId, idom: &HashMap<BlockId, BlockId>) -> bool {
    let mut cur = b;
    loop {
        if cur == a {
            return true;
        }
        match idom.get(&cur) {
            Some(&parent) if parent != cur => cur = parent,
            _ => return false,
        }
    }
}

// -------------------------------------------------------------------------
// Branches
// -------------------------------------------------------------------------

/// An edge of the control flow graph.
#[derive(Debug, Clone, PartialEq)]
struct Edge {
    target: BlockId,
    args: Vec<ValueId>,
}

/// How a block ends, with edges that cannot be told apart taken together.
enum Branch {
    Return,
    Always(Edge),
    If {
        cond: ValueId,
        then: Edge,
        otherwise: Edge,
    },
    Switch {
        value: ValueId,
        cases: Vec<(Vec<Constant>, Edge)>,
        default: Edge,
    },
}

impl Branch {
    fn edges(&self) -> Vec<&Edge> {
        match self {
            Branch::Return => vec![],
            Branch::Always(edge) => vec![edge],
            Branch::If {
                then, otherwise, ..
            } => vec![then, otherwise],
            Branch::Switch { cases, default, .. } => cases
                .iter()
                .map(|(_, edge)| edge)
                .chain([default])
                .collect(),
        }
    }
}

/// FuncIds of the builtins that the structurizer knows. Both are empty when
/// module context is not available, which disables what uses them.
#[derive(Default)]
struct KnownFids {
    /// Boolean-not builtins, used to simplify the condition of a `BrIf`.
    not: HashSet<crate::ir::func::FuncId>,
    /// Comparison builtin → its inverse (e.g. cmp_lt → cmp_ge), used by
    /// `is_boolean_inverse` to detect complementary pairs.
    cmp_inverse: HashMap<crate::ir::func::FuncId, crate::ir::func::FuncId>,
}

/// If `cond` is produced by a boolean `not` builtin call in `block`, the value
/// that is negated.
fn strip_not(func: &Function, known: &KnownFids, block: BlockId, cond: ValueId) -> Option<ValueId> {
    let inst = func.blocks[block]
        .insts
        .iter()
        .map(|&id| &func.insts[id])
        .find(|inst| inst.result == Some(cond))?;
    match &inst.op {
        Op::Call { func: callee, args } if known.not.contains(callee) && args.len() == 1 => {
            Some(args[0])
        }
        _ => None,
    }
}

fn branch(func: &Function, known: &KnownFids, block: BlockId) -> Branch {
    let edge = |target: &BlockId, args: &[ValueId]| Edge {
        target: *target,
        args: args.to_vec(),
    };
    match &func.blocks[block].terminator {
        Terminator::Return(_) => Branch::Return,
        Terminator::Br { target, args } => Branch::Always(edge(target, args)),
        Terminator::BrIf {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => {
            let then = edge(then_target, then_args);
            let otherwise = edge(else_target, else_args);
            if then == otherwise {
                return Branch::Always(then);
            }
            match strip_not(func, known, block, *cond) {
                Some(inner) => Branch::If {
                    cond: inner,
                    then: otherwise,
                    otherwise: then,
                },
                None => Branch::If {
                    cond: *cond,
                    then,
                    otherwise,
                },
            }
        }
        Terminator::Switch {
            value,
            cases,
            default,
        } => {
            let default = edge(&default.0, &default.1);
            let mut seen: Vec<&Constant> = Vec::new();
            let mut groups: Vec<(Vec<Constant>, Edge)> = Vec::new();
            for (constant, target, args) in cases {
                // The first case for a value is the one that is taken.
                if seen.contains(&constant) {
                    continue;
                }
                seen.push(constant);
                let edge = edge(target, args);
                if edge == default {
                    continue;
                }
                match groups.iter_mut().find(|(_, e)| *e == edge) {
                    Some((values, _)) => values.push(constant.clone()),
                    None => groups.push((vec![constant.clone()], edge)),
                }
            }
            if groups.is_empty() {
                return Branch::Always(default);
            }
            // Blocks are created in the order of the source.
            groups.sort_by_key(|(_, edge)| edge.target.index());
            Branch::Switch {
                value: *value,
                cases: groups,
                default,
            }
        }
    }
}

// -------------------------------------------------------------------------
// Loop detection
// -------------------------------------------------------------------------

/// A natural loop: header block + set of body blocks, header included.
struct NaturalLoop {
    header: BlockId,
    body: HashSet<BlockId>,
}

/// Detect natural loops via back edges (u→v where v dominates u). `order` has
/// the reachable blocks, and `cfg` only edges between those. The outer of two
/// nested loops is before the inner.
fn detect_loops(
    order: &[BlockId],
    cfg: &Cfg,
    idom: &HashMap<BlockId, BlockId>,
) -> Vec<NaturalLoop> {
    let mut loops = Vec::new();
    for &header in order {
        let mut body = HashSet::from([header]);
        let mut queue: VecDeque<BlockId> = cfg.preds[&header]
            .iter()
            .copied()
            .filter(|&latch| dominates(header, latch, idom))
            .collect();
        if queue.is_empty() {
            continue;
        }
        while let Some(block) = queue.pop_front() {
            if body.insert(block) {
                queue.extend(&cfg.preds[&block]);
            }
        }
        loops.push(NaturalLoop { header, body });
    }
    loops
}

// -------------------------------------------------------------------------
// Placement
// -------------------------------------------------------------------------

/// Where each block is written.
struct Placement {
    /// How each reachable block ends.
    branches: HashMap<BlockId, Branch>,
    headers: HashSet<BlockId>,
    /// The blocks that are written after the code of a block, in their order.
    after_block: HashMap<BlockId, Vec<BlockId>>,
    /// The blocks that are written after the loop with a header.
    after_loop: HashMap<BlockId, Vec<BlockId>>,
    /// Blocks in `after_loop` that a single edge leads to, back edges aside,
    /// and the arguments of that edge. They are assigned after the loop.
    loop_follow_args: HashMap<BlockId, Vec<ValueId>>,
    /// All blocks in `after_block` or `after_loop`.
    follows: HashSet<BlockId>,
}

impl Placement {
    fn new(func: &Function, known: &KnownFids) -> Result<Self, CoreError> {
        let mut branches: HashMap<BlockId, Branch> = HashMap::new();
        let mut cfg = Cfg {
            succs: HashMap::new(),
            preds: HashMap::from([(func.entry, vec![])]),
        };
        let mut queue = vec![func.entry];
        while let Some(block) = queue.pop() {
            if branches.contains_key(&block) {
                continue;
            }
            let branch = branch(func, known, block);
            let targets: Vec<BlockId> = branch.edges().iter().map(|e| e.target).collect();
            for &target in &targets {
                cfg.preds.entry(target).or_default().push(block);
                queue.push(target);
            }
            cfg.succs.insert(block, targets);
            branches.insert(block, branch);
        }

        let order = reverse_postorder(func.entry, &cfg.succs);
        let position: HashMap<BlockId, usize> =
            order.iter().enumerate().map(|(i, &b)| (b, i)).collect();
        let idom = compute_dominators_lt(func.entry, &cfg.preds, &cfg.succs);
        for &block in &order {
            for target in &cfg.succs[&block] {
                if position[target] <= position[&block] && !dominates(*target, block, &idom) {
                    return Err(CoreError::UnsupportedLowering {
                        function: func.name.clone(),
                        message: format!(
                            "irreducible control flow: the loop through {block:?} and {target:?} \
                             has more than one entry"
                        ),
                    });
                }
            }
        }
        let loops = detect_loops(&order, &cfg, &idom);

        let mut placement = Placement {
            branches,
            headers: loops.iter().map(|l| l.header).collect(),
            after_block: HashMap::new(),
            after_loop: HashMap::new(),
            loop_follow_args: HashMap::new(),
            follows: HashSet::new(),
        };
        let mut single: Vec<(BlockId, BlockId)> = Vec::new();
        for &block in &order {
            let from: Vec<BlockId> = cfg.preds[&block]
                .iter()
                .copied()
                .filter(|p| position[p] < position[&block])
                .collect();
            if let [pred] = from[..] {
                single.push((block, pred));
            } else if from.len() > 1 {
                let dominator = idom[&block];
                let left = loops
                    .iter()
                    .find(|l| l.body.contains(&dominator) && !l.body.contains(&block));
                match left {
                    Some(l) => placement.after_loop.entry(l.header).or_default(),
                    None => placement.after_block.entry(dominator).or_default(),
                }
                .push(block);
                placement.follows.insert(block);
            }
        }

        // How much code is written where a block is.
        let mut size: HashMap<BlockId, usize> = HashMap::new();
        for &block in order.iter().rev() {
            let own = size.entry(block).or_default();
            *own += 1 + func.blocks[block].insts.len();
            let own = *own;
            if block != func.entry {
                *size.entry(idom[&block]).or_default() += own;
            }
        }
        for l in &loops {
            if let Some((block, pred)) = placement.loop_follow(func, l, &single, &size) {
                let args = placement.branches[&pred]
                    .edges()
                    .into_iter()
                    .find(|e| e.target == block)
                    .map(|e| e.args.clone())
                    .unwrap_or_default();
                placement.loop_follow_args.insert(block, args);
                placement.follows.insert(block);
                let follows = placement.after_loop.entry(l.header).or_default();
                follows.push(block);
                follows.sort_by_key(|b| position[b]);
            }
        }
        Ok(placement)
    }

    /// The exit of a loop that is written after it although it could be written
    /// in the loop, where the only edge to it leaves (the second of the pair).
    ///
    /// None if several edges leave the loop to one block. That block is what
    /// follows the loop, and other exits are code to run before the `break`.
    /// Only if it is a mere `return` to which the header does not go can
    /// another one follow the loop, and each of those edges is a `return`.
    ///
    /// The exit that the header takes makes the loop a `while` with a
    /// condition. Otherwise the largest exit stays out of the loop. A mere
    /// `return` is best written where it is.
    fn loop_follow(
        &self,
        func: &Function,
        l: &NaturalLoop,
        single: &[(BlockId, BlockId)],
        size: &HashMap<BlockId, usize>,
    ) -> Option<(BlockId, BlockId)> {
        let from_header = self.branches[&l.header].edges();
        let shared = self.after_loop.get(&l.header).into_iter().flatten();
        if shared.into_iter().any(|&block| {
            returned(func, block).is_none() || from_header.iter().any(|e| e.target == block)
        }) {
            return None;
        }
        let exits: Vec<(BlockId, BlockId)> = single
            .iter()
            .copied()
            .filter(|(block, pred)| {
                l.body.contains(pred) && !l.body.contains(block) && !self.follows.contains(block)
            })
            .collect();
        let from_header = exits.iter().copied().find(|&(_, pred)| pred == l.header);
        from_header
            .filter(|&(block, _)| returned(func, block).is_none())
            .or_else(|| {
                exits
                    .iter()
                    .copied()
                    .filter(|&(block, _)| returned(func, block).is_none())
                    .max_by_key(|(block, _)| size[block])
            })
            .or(from_header)
    }
}

/// The blocks that are reachable from `entry`, each before those its edges
/// lead to, back edges aside.
fn reverse_postorder(entry: BlockId, succs: &HashMap<BlockId, Vec<BlockId>>) -> Vec<BlockId> {
    let mut order = Vec::new();
    let mut visited = HashSet::from([entry]);
    let mut stack = vec![(entry, 0)];
    while let Some((block, next)) = stack.last_mut() {
        // The last successor first, which puts the first one first in the end.
        let succs = &succs[block];
        if *next < succs.len() {
            let succ = succs[succs.len() - 1 - *next];
            *next += 1;
            if visited.insert(succ) {
                stack.push((succ, 0));
            }
        } else {
            order.push(*block);
            stack.pop();
        }
    }
    order.reverse();
    order
}

/// What `block` returns, if that is all it does.
fn returned(func: &Function, block: BlockId) -> Option<Option<ValueId>> {
    match &func.blocks[block].terminator {
        Terminator::Return(value) if func.blocks[block].insts.is_empty() => Some(*value),
        _ => None,
    }
}

// -------------------------------------------------------------------------
// Structurizer
// -------------------------------------------------------------------------

/// How deep shapes may nest. Decompiled functions can have thousands of
/// blocks in nested branches, which would overflow the stack here and in the
/// passes after this. Exceeding it is a hard error.
const MAX_DEPTH: usize = 200;

#[derive(Clone, Copy, PartialEq)]
enum FrameKind {
    Loop { header: BlockId },
    Switch,
    Block,
}

/// Something that encloses the code being written and can be left.
struct Frame {
    kind: FrameKind,
    /// The block that runs when it is left. None if that is the end of the
    /// function.
    follow: Option<BlockId>,
    /// Set once something needs it.
    label: Option<Label>,
}

/// Writes blocks where [`Placement`] puts them.
///
/// `next` is always the block that runs when the code being written comes to
/// its end.
struct Structurizer<'a> {
    func: &'a Function,
    known: &'a KnownFids,
    placement: &'a Placement,
    /// What encloses the current position, innermost last.
    frames: Vec<Frame>,
    labels: u32,
    depth: usize,
    /// Blocks that were written.
    written: HashSet<BlockId>,
    /// Blocks that an exit leads to which is no `return`.
    reached: HashSet<BlockId>,
    /// The first error. Once set, `structurize` fails.
    error: Option<CoreError>,
}

impl Structurizer<'_> {
    fn refuse(&mut self, message: String) {
        if self.error.is_none() {
            self.error = Some(CoreError::UnsupportedLowering {
                function: self.func.name.clone(),
                message,
            });
        }
    }

    fn assigns(&self, target: BlockId, args: &[ValueId], out: &mut Vec<Shape>) {
        let assigns: Vec<BlockArgAssign> = self.func.blocks[target]
            .params
            .iter()
            .zip(args)
            .filter(|(param, &src)| param.value != src)
            .map(|(param, &src)| BlockArgAssign {
                dst: param.value,
                src,
            })
            .collect();
        if !assigns.is_empty() {
            out.push(Shape::Assign(assigns));
        }
    }

    /// Write `start` and all it dominates that is not written after something
    /// around it.
    fn region(&mut self, start: BlockId, next: Option<BlockId>, out: &mut Vec<Shape>) {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.refuse(format!(
                "control flow nests deeper than {MAX_DEPTH} levels at block {start:?}"
            ));
        } else {
            let mut block = Some(start);
            while let Some(b) = block {
                let is_loop = self.placement.headers.contains(&b);
                block = self.block_and_follows(b, is_loop, next, out);
            }
        }
        self.depth -= 1;
    }

    /// Write one block, or the loop it starts, with what is written after it.
    /// Returns the block whose code comes next, if it is not written yet.
    fn block_and_follows(
        &mut self,
        block: BlockId,
        is_loop: bool,
        next: Option<BlockId>,
        out: &mut Vec<Shape>,
    ) -> Option<BlockId> {
        let placement = self.placement;
        let follows = if is_loop {
            placement.after_loop.get(&block)
        } else {
            placement.after_block.get(&block)
        };
        let follows: &[BlockId] = follows.map_or(&[], Vec::as_slice);
        for &follow in follows.iter().rev() {
            self.frames.push(Frame {
                kind: FrameKind::Block,
                follow: Some(follow),
                label: None,
            });
        }

        let mut code = Vec::new();
        let after = follows.first().copied().or(next);
        let mut rest = if is_loop {
            self.write_loop(block, after, &mut code);
            None
        } else {
            self.block(block, after, &mut code)
        };
        for (i, &follow) in follows.iter().enumerate() {
            if let Some(rest) = rest.take() {
                self.region(rest, Some(follow), &mut code);
            }
            if let Some(label) = self.frames.pop().and_then(|frame| frame.label) {
                code = vec![Shape::Labeled {
                    label,
                    body: Box::new(seq(code)),
                }];
            }
            // Every edge to a mere `return` may have become one itself.
            if !self.reached.contains(&follow) && returned(self.func, follow).is_some() {
                self.written.insert(follow);
                continue;
            }
            if let Some(args) = placement.loop_follow_args.get(&follow) {
                self.assigns(follow, args, &mut code);
            }
            match follows.get(i + 1) {
                Some(&after) => self.region(follow, Some(after), &mut code),
                None => rest = Some(follow),
            }
        }
        out.append(&mut code);
        rest
    }

    fn write_loop(&mut self, header: BlockId, next: Option<BlockId>, out: &mut Vec<Shape>) {
        self.frames.push(Frame {
            kind: FrameKind::Loop { header },
            follow: next,
            label: None,
        });
        let mut body = Vec::new();
        if let Some(rest) = self.block_and_follows(header, false, Some(header), &mut body) {
            self.region(rest, Some(header), &mut body);
        }
        let label = self.frames.pop().and_then(|frame| frame.label);

        // `if (cond) break;` at the start is the condition of the loop.
        let condition = match &body[..] {
            [Shape::Block(b), Shape::IfElse {
                cond,
                then_body,
                else_body,
            }, ..]
                if *b == header =>
            {
                let empty = Shape::Seq(vec![]);
                match (&**then_body, &**else_body) {
                    (Shape::Break(None), other) if *other == empty => Some((*cond, true)),
                    (other, Shape::Break(None)) if *other == empty => Some((*cond, false)),
                    _ => None,
                }
            }
            _ => None,
        };
        out.push(match condition {
            Some((cond, cond_negated)) => {
                body.drain(..2);
                Shape::WhileLoop {
                    label,
                    header,
                    cond,
                    cond_negated,
                    body: Box::new(seq(body)),
                }
            }
            None => Shape::Loop {
                label,
                body: Box::new(seq(body)),
            },
        });
    }

    /// Write a block and what is only reached from it. Returns the block whose
    /// code comes next, if it is not written yet.
    fn block(
        &mut self,
        block: BlockId,
        next: Option<BlockId>,
        out: &mut Vec<Shape>,
    ) -> Option<BlockId> {
        if !self.written.insert(block) {
            self.refuse(format!("internal: {block:?} is written twice"));
            return None;
        }
        out.push(Shape::Block(block));
        let placement = self.placement;
        match &placement.branches[&block] {
            Branch::Return => None,
            Branch::Always(edge) => self.edge(edge, next, out),
            Branch::If {
                cond,
                then,
                otherwise,
            } => {
                // An arm that leaves needs no `else` after it: the other one
                // is then the code after the `if`.
                let leaves_else = |else_body| Shape::IfElse {
                    cond: *cond,
                    then_body: Box::new(Shape::Seq(vec![])),
                    else_body: Box::new(else_body),
                };
                let mut else_body = None;
                if self.is_short(otherwise) && !self.is_short(then) {
                    let body = self.arm(otherwise, next);
                    if !self.completes(&body) {
                        out.push(leaves_else(body));
                        return self.edge(then, next, out);
                    }
                    else_body = Some(body);
                }
                let then_body = self.arm(then, next);
                if !self.completes(&then_body) {
                    out.push(Shape::IfElse {
                        cond: *cond,
                        then_body: Box::new(then_body),
                        else_body: Box::new(Shape::Seq(vec![])),
                    });
                    match else_body {
                        Some(body) => out.push(body),
                        None => return self.edge(otherwise, next, out),
                    }
                    return None;
                }
                let else_body = match else_body {
                    Some(body) => body,
                    None => self.arm(otherwise, next),
                };
                if self.is_short(otherwise) && !self.completes(&else_body) {
                    out.push(leaves_else(else_body));
                    out.push(then_body);
                } else {
                    out.push(self.if_or_logical(*cond, then_body, else_body));
                }
                None
            }
            Branch::Switch {
                value,
                cases,
                default,
            } => {
                self.frames.push(Frame {
                    kind: FrameKind::Switch,
                    follow: next,
                    label: None,
                });
                let cases = cases
                    .iter()
                    .map(|(values, edge)| SwitchCase {
                        values: values.clone(),
                        body: self.arm(edge, next),
                    })
                    .collect();
                let default_body = Box::new(self.arm(default, next));
                self.frames.pop();
                out.push(Shape::Switch {
                    value: *value,
                    cases,
                    default_body,
                });
                None
            }
        }
    }

    /// Whether an edge leads to no more than one block that is written there.
    fn is_short(&self, edge: &Edge) -> bool {
        self.is_exit(edge.target) || matches!(self.placement.branches[&edge.target], Branch::Return)
    }

    /// Whether an edge to `target` is an exit rather than the place where
    /// `target` is written.
    fn is_exit(&self, target: BlockId) -> bool {
        self.placement.follows.contains(&target) || self.is_enclosing_loop(target)
    }

    fn is_enclosing_loop(&self, header: BlockId) -> bool {
        let kind = FrameKind::Loop { header };
        self.frames.iter().any(|f| f.kind == kind)
    }

    /// The code for an edge and all that is written where it leads.
    fn arm(&mut self, edge: &Edge, next: Option<BlockId>) -> Shape {
        let mut code = Vec::new();
        if let Some(rest) = self.edge(edge, next, &mut code) {
            self.region(rest, next, &mut code);
        }
        seq(code)
    }

    /// Take an edge. Returns the block it leads to if that is to be written
    /// here.
    fn edge(
        &mut self,
        edge: &Edge,
        next: Option<BlockId>,
        out: &mut Vec<Shape>,
    ) -> Option<BlockId> {
        if self.is_exit(edge.target) {
            self.exit(edge, next, out);
            return None;
        }
        self.assigns(edge.target, &edge.args, out);
        Some(edge.target)
    }

    /// Go to a block that is written elsewhere.
    fn exit(&mut self, edge: &Edge, next: Option<BlockId>, out: &mut Vec<Shape>) {
        let target = edge.target;
        let to = Some(target);
        let nearest = self
            .frames
            .iter()
            .rev()
            .find(|f| f.kind != FrameKind::Block);
        let nearest_loop = self
            .frames
            .iter()
            .rev()
            .find(|f| matches!(f.kind, FrameKind::Loop { .. }));
        let exit = if to == next {
            None
        } else if nearest.is_some_and(|f| f.follow == to) {
            Some(Shape::Break(None))
        } else if nearest_loop.is_some_and(|f| f.kind == FrameKind::Loop { header: target }) {
            Some(Shape::Continue(None))
        } else if let Some(value) = returned(self.func, target) {
            // A `return` is as short as the exit would be, and needs no label.
            let params = &self.func.blocks[target].params;
            let value = value.map(|v| {
                let param = params.iter().position(|p| p.value == v);
                param.map_or(v, |i| edge.args[i])
            });
            out.push(Shape::Return(value));
            return;
        } else {
            let frame = self.frames.iter_mut().rev().find(|f| match f.kind {
                FrameKind::Loop { header } => header == target || f.follow == to,
                FrameKind::Block => f.follow == to,
                FrameKind::Switch => false,
            });
            let Some(frame) = frame else {
                self.refuse(format!("internal: nothing leads to {target:?}"));
                return;
            };
            let label = *frame.label.get_or_insert_with(|| {
                self.labels += 1;
                Label(self.labels)
            });
            Some(if frame.kind == (FrameKind::Loop { header: target }) {
                Shape::Continue(Some(label))
            } else {
                Shape::Break(Some(label))
            })
        };
        self.reached.insert(target);
        if self.is_enclosing_loop(target) || !self.placement.loop_follow_args.contains_key(&target)
        {
            self.assigns(target, &edge.args, out);
        }
        out.extend(exit);
    }

    /// Whether the code may come to its end. If in doubt, it may.
    fn completes(&self, shape: &Shape) -> bool {
        match shape {
            Shape::Break(_) | Shape::Continue(_) | Shape::Return(_) => false,
            Shape::Block(b) => !matches!(self.func.blocks[*b].terminator, Terminator::Return(_)),
            Shape::Seq(parts) => parts.last().is_none_or(|last| self.completes(last)),
            Shape::IfElse {
                then_body,
                else_body,
                ..
            } => self.completes(then_body) || self.completes(else_body),
            _ => true,
        }
    }

    /// `if (cond) { then } else { otherwise }`, or the value it computes if that
    /// is all it does:
    ///
    /// - `phi = cond || rhs` for `if (cond) { phi = cond } else { ..; phi = rhs }`
    /// - `phi = cond && rhs` for `if (cond) { ..; phi = rhs } else { phi = cond }`
    ///
    /// The arm that is not evaluated may assign the opposite of `cond` instead,
    /// if that arm runs in the other case. Compilers emit a separate inverse
    /// comparison for it (`CmpLt` for the branch, `CmpGe` for the value):
    ///
    /// - `phi = !cond && rhs` for `if (cond) { phi = !cond } else { ..; phi = rhs }`
    /// - `phi = !cond || rhs` for `if (cond) { ..; phi = rhs } else { phi = !cond }`
    fn if_or_logical(&self, cond: ValueId, then_body: Shape, else_body: Shape) -> Shape {
        for (short, long, short_is_then) in [
            (&then_body, &else_body, true),
            (&else_body, &then_body, false),
        ] {
            let Shape::Assign(assigns) = short else {
                continue;
            };
            let [BlockArgAssign { dst: phi, src: lhs }] = assigns[..] else {
                continue;
            };
            let or = if lhs == cond {
                short_is_then
            } else if is_boolean_inverse(
                self.func,
                lhs,
                cond,
                &self.known.not,
                &self.known.cmp_inverse,
            ) {
                !short_is_then
            } else {
                continue;
            };
            let Some((rhs_body, rhs)) = split_result(long, phi) else {
                continue;
            };
            let rhs_body = Box::new(rhs_body);
            return if or {
                Shape::LogicalOr {
                    cond: lhs,
                    phi,
                    rhs_body,
                    rhs,
                }
            } else {
                Shape::LogicalAnd {
                    cond: lhs,
                    phi,
                    rhs_body,
                    rhs,
                }
            };
        }
        Shape::IfElse {
            cond,
            then_body: Box::new(then_body),
            else_body: Box::new(else_body),
        }
    }
}

/// If all that `shape` leaves behind is a value for `phi`, the code before and
/// that value. The value is `phi` itself if a logical operation at the end of
/// the code gives it.
fn split_result(shape: &Shape, phi: ValueId) -> Option<(Shape, ValueId)> {
    let parts = match shape {
        Shape::Seq(parts) => &parts[..],
        single => std::slice::from_ref(single),
    };
    match parts.split_last()? {
        (Shape::Assign(assigns), before) => match assigns[..] {
            [BlockArgAssign { dst, src }] if dst == phi => Some((seq(before.to_vec()), src)),
            _ => None,
        },
        (Shape::LogicalOr { phi: p, .. } | Shape::LogicalAnd { phi: p, .. }, _) if *p == phi => {
            Some((shape.clone(), phi))
        }
        _ => None,
    }
}

// -------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------

/// Check if two values are boolean inverses of each other.
///
/// Recognizes:
/// - `not_bool(a)` vs `a`
/// - `cmp_*(x, y)` vs `cmp_inv*(x, y)` where the two FuncIds are in `cmp_inv_fids`
///
/// Comparison operands are considered equal if they share the same `ValueId`.
fn is_boolean_inverse(
    func: &Function,
    a: ValueId,
    b: ValueId,
    not_fids: &std::collections::HashSet<crate::ir::func::FuncId>,
    cmp_inv_fids: &HashMap<crate::ir::func::FuncId, crate::ir::func::FuncId>,
) -> bool {
    let a_op = func
        .insts
        .iter()
        .find_map(|(_, inst)| (inst.result == Some(a)).then_some(&inst.op));
    let b_op = func
        .insts
        .iter()
        .find_map(|(_, inst)| (inst.result == Some(b)).then_some(&inst.op));
    let is_not_of = |op: &Op, val: ValueId| {
        if let Op::Call {
            func: callee_fid,
            args,
        } = op
        {
            not_fids.contains(callee_fid) && args.len() == 1 && args[0] == val
        } else {
            false
        }
    };
    // Check not_bool patterns.
    if matches!((a_op, b_op), (Some(a_op), _) if is_not_of(a_op, b)) {
        return true;
    }
    if matches!((a_op, b_op), (_, Some(b_op)) if is_not_of(b_op, a)) {
        return true;
    }
    // Check complementary cmp calls: cmp_*(x, y) vs cmp_inv*(x, y).
    if !cmp_inv_fids.is_empty() {
        if let (
            Some(Op::Call {
                func: fa,
                args: args_a,
            }),
            Some(Op::Call {
                func: fb,
                args: args_b,
            }),
        ) = (a_op, b_op)
        {
            if args_a.len() == 2 && args_b.len() == 2 {
                if let Some(&inv_of_a) = cmp_inv_fids.get(fa) {
                    if inv_of_a == *fb
                        && vals_equiv(func, args_a[0], args_b[0])
                        && vals_equiv(func, args_a[1], args_b[1])
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Check if two values are equivalent: same `ValueId` or identical constants.
fn vals_equiv(func: &Function, a: ValueId, b: ValueId) -> bool {
    if a == b {
        return true;
    }
    let a_const = func.insts.iter().find_map(|(_, inst)| match &inst.op {
        Op::Const(c) if inst.result == Some(a) => Some(c.clone()),
        _ => None,
    });
    let b_const = func.insts.iter().find_map(|(_, inst)| match &inst.op {
        Op::Const(c) if inst.result == Some(b) => Some(c.clone()),
        _ => None,
    });
    matches!((a_const, b_const), (Some(a), Some(b)) if a == b)
}

// -------------------------------------------------------------------------
// Public API
// -------------------------------------------------------------------------

/// Structurize a function's CFG into a `Shape` tree.
///
/// `not_fids`: FuncIds of boolean-not builtins.  When provided, BrIf condition
/// simplification can detect `not(x)` patterns.  Pass an empty set (or use
/// [`structurize`]) when module context is not available.
pub fn structurize_with_not_fids(
    func: &Function,
    not_fids: std::collections::HashSet<crate::ir::func::FuncId>,
) -> Result<Shape, CoreError> {
    structurize_with_cmp_inv_fids(func, not_fids, HashMap::new())
}

pub fn structurize_with_cmp_inv_fids(
    func: &Function,
    not_fids: std::collections::HashSet<crate::ir::func::FuncId>,
    cmp_inv_fids: HashMap<crate::ir::func::FuncId, crate::ir::func::FuncId>,
) -> Result<Shape, CoreError> {
    let known = KnownFids {
        not: not_fids,
        cmp_inverse: cmp_inv_fids,
    };
    let placement = Placement::new(func, &known)?;
    let mut s = Structurizer {
        func,
        known: &known,
        placement: &placement,
        frames: Vec::new(),
        labels: 0,
        depth: 0,
        written: HashSet::new(),
        reached: HashSet::new(),
        error: None,
    };
    let mut code = Vec::new();
    s.region(func.entry, None, &mut code);
    if s.error.is_none() && s.written.len() != placement.branches.len() {
        s.refuse(format!(
            "internal: {} of {} reachable blocks are written",
            s.written.len(),
            placement.branches.len()
        ));
    }
    match s.error {
        Some(e) => Err(e),
        None => Ok(seq(code)),
    }
}

pub fn structurize(func: &Function) -> Result<Shape, CoreError> {
    structurize_with_not_fids(func, std::collections::HashSet::new())
}

// -------------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::builder::FunctionBuilder;
    use crate::ir::TypeVarAllocator;
    use crate::ir::{CmpKind, FunctionSig, Type, Visibility};

    /// `shape` and all in it, outer before inner.
    fn all(shape: &Shape) -> Vec<&Shape> {
        let inner: Vec<&Shape> = match shape {
            Shape::Seq(parts) => parts.iter().collect(),
            Shape::IfElse {
                then_body,
                else_body,
                ..
            } => vec![then_body, else_body],
            Shape::WhileLoop { body, .. }
            | Shape::Loop { body, .. }
            | Shape::Labeled { body, .. } => vec![body],
            Shape::LogicalOr { rhs_body, .. } | Shape::LogicalAnd { rhs_body, .. } => {
                vec![rhs_body]
            }
            Shape::Switch {
                cases,
                default_body,
                ..
            } => cases
                .iter()
                .map(|case| &case.body)
                .chain([&**default_body])
                .collect(),
            _ => vec![],
        };
        std::iter::once(shape)
            .chain(inner.into_iter().flat_map(all))
            .collect()
    }

    fn assign(dst: ValueId, src: ValueId) -> Shape {
        Shape::Assign(vec![BlockArgAssign { dst, src }])
    }

    #[test]
    fn test_single_block() {
        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new("id", sig, Visibility::Public, &TypeVarAllocator::new());
        let a = fb.param(0);
        fb.ret(Some(a));

        let func = fb.build();
        let shape = structurize(&func).unwrap();
        assert_eq!(shape, Shape::Block(func.entry));
    }

    #[test]
    fn test_linear_chain() {
        // entry → b1 → b2 (return)
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("chain", sig, Visibility::Public, &TypeVarAllocator::new());

        let b1 = fb.create_block();
        let b2 = fb.create_block();

        fb.br(b1, &[]).unwrap();
        fb.switch_to_block(b1);
        fb.br(b2, &[]).unwrap();
        fb.switch_to_block(b2);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        // Should be Seq([Block(entry), Block(b1), Block(b2)])
        match &shape {
            Shape::Seq(parts) => {
                assert_eq!(parts.len(), 3);
                assert_eq!(parts[0], Shape::Block(func.entry));
            }
            _ => panic!("Expected Seq, got {shape:?}"),
        }
    }

    #[test]
    fn test_if_else_diamond() {
        //   entry: br_if cond, then, else
        //   then:  br merge
        //   else:  br merge
        //   merge: return
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("diamond", sig, Visibility::Public, &TypeVarAllocator::new());
        let cond = fb.param(0);

        let then_block = fb.create_block();
        let else_block = fb.create_block();
        let merge_block = fb.create_block();

        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        fb.switch_to_block(then_block);
        fb.br(merge_block, &[]).unwrap();

        fb.switch_to_block(else_block);
        fb.br(merge_block, &[]).unwrap();

        fb.switch_to_block(merge_block);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        // Should contain an IfElse.
        fn has_if_else(shape: &Shape) -> bool {
            match shape {
                Shape::IfElse { .. } => true,
                Shape::Seq(parts) => parts.iter().any(has_if_else),
                _ => false,
            }
        }
        assert!(has_if_else(&shape), "Expected IfElse in {shape:?}");
    }

    #[test]
    fn test_if_then() {
        //   entry: br_if cond, then, merge
        //   then:  br merge
        //   merge: return
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("if_then", sig, Visibility::Public, &TypeVarAllocator::new());
        let cond = fb.param(0);

        let then_block = fb.create_block();
        let merge_block = fb.create_block();

        fb.br_if(cond, then_block, &[], merge_block, &[]).unwrap();

        fb.switch_to_block(then_block);
        fb.br(merge_block, &[]).unwrap();

        fb.switch_to_block(merge_block);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        fn has_if_else(shape: &Shape) -> bool {
            match shape {
                Shape::IfElse { .. } => true,
                Shape::Seq(parts) => parts.iter().any(has_if_else),
                _ => false,
            }
        }
        assert!(has_if_else(&shape), "Expected IfElse in {shape:?}");

        // The else body should be empty (Seq([])) since else goes directly
        // to merge.
        fn find_if_else(shape: &Shape) -> Option<&Shape> {
            match shape {
                s @ Shape::IfElse { .. } => Some(s),
                Shape::Seq(parts) => parts.iter().find_map(find_if_else),
                _ => None,
            }
        }
        if let Some(Shape::IfElse { else_body, .. }) = find_if_else(&shape) {
            assert_eq!(**else_body, Shape::Seq(vec![]));
        }
    }

    #[test]
    fn test_while_loop() {
        //   entry:  br header
        //   header: br_if cond, body, exit
        //   body:   br header
        //   exit:   return
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "while_loop",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);

        let header = fb.create_block();
        let body = fb.create_block();
        let exit = fb.create_block();

        fb.br(header, &[]).unwrap();

        fb.switch_to_block(header);
        fb.br_if(cond, body, &[], exit, &[]).unwrap();

        fb.switch_to_block(body);
        fb.br(header, &[]).unwrap();

        fb.switch_to_block(exit);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        fn has_while(shape: &Shape) -> bool {
            match shape {
                Shape::WhileLoop { .. } => true,
                Shape::Seq(parts) => parts.iter().any(has_while),
                _ => false,
            }
        }
        assert!(has_while(&shape), "Expected WhileLoop in {shape:?}");
    }

    #[test]
    fn test_for_loop() {
        //   entry:  v_init = 0; br header(v_init)
        //   header(v_i): v_cond = v_i < 10; br_if v_cond, body, exit
        //   body:   v_next = v_i + 1; br header(v_next)
        //   exit:   return
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "for_loop",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );

        let (header, header_vals) = fb.create_block_with_params(&[Type::Float(64)]);
        let body = fb.create_block();
        let exit = fb.create_block();

        let v_init = fb.const_float(0.0);
        fb.br(header, &[v_init]).unwrap();

        fb.switch_to_block(header);
        let v_i = header_vals[0];
        let v_n = fb.const_float(10.0);
        let v_cond = fb.cmp(CmpKind::Lt, v_i, v_n);
        fb.br_if(v_cond, body, &[], exit, &[]).unwrap();

        fb.switch_to_block(body);
        let v_one = fb.const_float(1.0);
        let v_next = fb.add(v_i, v_one).unwrap();
        fb.br(header, &[v_next]).unwrap();

        fb.switch_to_block(exit);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        // The counter is set before the loop and at the end of its body.
        let Shape::Seq(parts) = &shape else {
            panic!("expected Seq, got {shape:?}")
        };
        assert!(parts.contains(&assign(v_i, v_init)), "{shape:?}");
        let Some(Shape::WhileLoop { body: inner, .. }) = parts
            .iter()
            .find(|part| matches!(part, Shape::WhileLoop { .. }))
        else {
            panic!("expected WhileLoop in {shape:?}")
        };
        assert_eq!(
            **inner,
            Shape::Seq(vec![Shape::Block(body), assign(v_i, v_next)])
        );
    }

    #[test]
    fn test_general_loop() {
        //   entry:  br header
        //   header: <compute>; br body
        //   body:   br_if cond, exit, header  (exit in middle)
        //   exit:   return
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "general_loop",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);

        let header = fb.create_block();
        let body = fb.create_block();
        let exit = fb.create_block();

        fb.br(header, &[]).unwrap();

        fb.switch_to_block(header);
        fb.br(body, &[]).unwrap();

        fb.switch_to_block(body);
        fb.br_if(cond, exit, &[], header, &[]).unwrap();

        fb.switch_to_block(exit);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        fn has_loop(shape: &Shape) -> bool {
            match shape {
                Shape::Loop { .. } => true,
                Shape::Seq(parts) => parts.iter().any(has_loop),
                _ => false,
            }
        }
        assert!(has_loop(&shape), "Expected Loop in {shape:?}");
    }

    #[test]
    fn test_nested_if_in_loop() {
        //   entry: br header
        //   header: br_if cond, if_then, if_else
        //   if_then: br merge
        //   if_else: br merge
        //   merge: br_if loop_cond, header, exit
        //   exit: return
        //
        // This is a general loop (exit not at header) with if/else inside.
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("nested", sig, Visibility::Public, &TypeVarAllocator::new());
        let cond = fb.param(0);
        let loop_cond = fb.param(1);

        let header = fb.create_block();
        let if_then = fb.create_block();
        let if_else = fb.create_block();
        let merge = fb.create_block();
        let exit = fb.create_block();

        fb.br(header, &[]).unwrap();

        fb.switch_to_block(header);
        fb.br_if(cond, if_then, &[], if_else, &[]).unwrap();

        fb.switch_to_block(if_then);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(if_else);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        fb.br_if(loop_cond, header, &[], exit, &[]).unwrap();

        fb.switch_to_block(exit);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        fn has_loop(shape: &Shape) -> bool {
            match shape {
                Shape::Loop { .. } => true,
                Shape::Seq(parts) => parts.iter().any(has_loop),
                _ => false,
            }
        }
        assert!(has_loop(&shape), "Expected Loop in {shape:?}");
    }

    #[test]
    fn test_dominators() {
        //   entry → a, b
        //   a → merge
        //   b → merge
        //   merge → (return)
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "dom_test",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);

        let a = fb.create_block();
        let b = fb.create_block();
        let merge = fb.create_block();

        fb.br_if(cond, a, &[], b, &[]).unwrap();

        fb.switch_to_block(a);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(b);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        fb.ret(None);

        let func = fb.build();
        let cfg = build_cfg(&func);
        let idom = compute_dominators_lt(func.entry, &cfg.preds, &cfg.succs);

        // Entry dominates everything.
        assert!(dominates(func.entry, a, &idom));
        assert!(dominates(func.entry, b, &idom));
        assert!(dominates(func.entry, merge, &idom));

        // a does not dominate merge (b also reaches it).
        assert!(!dominates(a, merge, &idom));
        assert!(!dominates(b, merge, &idom));

        // merge's idom should be entry.
        assert_eq!(idom[&merge], func.entry);
    }

    #[test]
    fn test_logical_or_trailing_merge_assigns() {
        // entry: br_if cond, merge(cond), else_mid()
        // else_mid: v_cmp = cmp.gt ...; br merge(v_cmp)
        // merge(v_phi): return v_phi
        //
        // This is the short-circuit OR pattern: v_phi = cond || v_cmp.
        // The structurizer should upgrade the IfElse to LogicalOr.
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Int(64), Type::Int(64)],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "trailing_else",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);
        let a = fb.param(1);
        let b = fb.param(2);

        let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);
        let else_mid = fb.create_block();

        // entry: br_if cond → merge(cond), else_mid()
        fb.br_if(cond, merge, &[cond], else_mid, &[]).unwrap();

        // else_mid: v_cmp = a > b; br merge(v_cmp)
        fb.switch_to_block(else_mid);
        let v_cmp = fb.cmp(CmpKind::Gt, a, b);
        fb.br(merge, &[v_cmp]).unwrap();

        // merge(v_phi): return v_phi
        fb.switch_to_block(merge);
        let v_phi = merge_vals[0];
        fb.ret(Some(v_phi));

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        // Should produce LogicalOr.
        fn find_logical_or(shape: &Shape) -> Option<&Shape> {
            match shape {
                s @ Shape::LogicalOr { .. } => Some(s),
                Shape::Seq(parts) => parts.iter().find_map(find_logical_or),
                _ => None,
            }
        }

        let lo = find_logical_or(&shape).expect("Expected LogicalOr in shape");
        if let Shape::LogicalOr {
            cond: lo_cond,
            phi,
            rhs,
            ..
        } = lo
        {
            assert_eq!(*lo_cond, cond);
            assert_eq!(*phi, v_phi);
            assert_eq!(*rhs, v_cmp);
        } else {
            unreachable!();
        }
    }

    #[test]
    fn test_if_else_both_trailing_assigns() {
        // entry: br_if cond, then_mid(), else_mid()
        // then_mid: v1 = const 1; br merge(v1)
        // else_mid: v2 = const 2; br merge(v2)
        // merge(v_phi): return
        //
        // Both branches go through intermediate blocks before reaching
        // merge with args. Verify both sets of assigns are captured.
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "trailing_both",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);

        let then_mid = fb.create_block();
        let else_mid = fb.create_block();
        let (merge, merge_vals) = fb.create_block_with_params(&[Type::Int(64)]);

        fb.br_if(cond, then_mid, &[], else_mid, &[]).unwrap();

        fb.switch_to_block(then_mid);
        let v1 = fb.const_int64(1);
        fb.br(merge, &[v1]).unwrap();

        fb.switch_to_block(else_mid);
        let v2 = fb.const_int64(2);
        fb.br(merge, &[v2]).unwrap();

        fb.switch_to_block(merge);
        let v_phi = merge_vals[0];
        fb.ret(Some(v_phi));

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        let expected = Shape::IfElse {
            cond,
            then_body: Box::new(Shape::Seq(vec![Shape::Block(then_mid), assign(v_phi, v1)])),
            else_body: Box::new(Shape::Seq(vec![Shape::Block(else_mid), assign(v_phi, v2)])),
        };
        assert!(all(&shape).contains(&&expected), "{shape:?}");
    }

    #[test]
    fn test_logical_and() {
        // entry: br_if cond, then_mid(), merge(cond)
        // then_mid: v_cmp = cmp.lt ...; br merge(v_cmp)
        // merge(v_phi): return v_phi
        //
        // Short-circuit AND: v_phi = cond && v_cmp.
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Int(64), Type::Int(64)],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "logical_and",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);
        let a = fb.param(1);
        let b = fb.param(2);

        let then_mid = fb.create_block();
        let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);

        // entry: br_if cond → then_mid(), merge(cond)
        fb.br_if(cond, then_mid, &[], merge, &[cond]).unwrap();

        // then_mid: v_cmp = a < b; br merge(v_cmp)
        fb.switch_to_block(then_mid);
        let v_cmp = fb.cmp(CmpKind::Lt, a, b);
        fb.br(merge, &[v_cmp]).unwrap();

        // merge(v_phi): return v_phi
        fb.switch_to_block(merge);
        let v_phi = merge_vals[0];
        fb.ret(Some(v_phi));

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        fn find_logical_and(shape: &Shape) -> Option<&Shape> {
            match shape {
                s @ Shape::LogicalAnd { .. } => Some(s),
                Shape::Seq(parts) => parts.iter().find_map(find_logical_and),
                _ => None,
            }
        }

        let la = find_logical_and(&shape).expect("Expected LogicalAnd in shape");
        if let Shape::LogicalAnd {
            cond: la_cond,
            phi,
            rhs,
            ..
        } = la
        {
            assert_eq!(*la_cond, cond);
            assert_eq!(*phi, v_phi);
            assert_eq!(*rhs, v_cmp);
        } else {
            unreachable!();
        }
    }

    #[test]
    fn test_logical_or_with_empty_body() {
        // entry: br_if cond, merge(cond), else_block()
        // else_block: br merge(other)   ← no intermediate computation
        // merge(v_phi): return v_phi
        //
        // Simplest OR: v_phi = cond || other (rhs_body is empty).
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Bool],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "or_simple",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);
        let other = fb.param(1);

        let else_block = fb.create_block();
        let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);

        fb.br_if(cond, merge, &[cond], else_block, &[]).unwrap();

        fb.switch_to_block(else_block);
        fb.br(merge, &[other]).unwrap();

        fb.switch_to_block(merge);
        let v_phi = merge_vals[0];
        fb.ret(Some(v_phi));

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        fn find_logical_or(shape: &Shape) -> Option<&Shape> {
            match shape {
                s @ Shape::LogicalOr { .. } => Some(s),
                Shape::Seq(parts) => parts.iter().find_map(find_logical_or),
                _ => None,
            }
        }

        let lo = find_logical_or(&shape).expect("Expected LogicalOr in shape");
        if let Shape::LogicalOr { rhs_body, .. } = lo {
            // The rhs_body should contain only Block(else_block) which
            // has no non-terminator instructions.
            assert!(
                matches!(**rhs_body, Shape::Block(_)),
                "Expected Block in rhs_body, got: {rhs_body:?}"
            );
        } else {
            unreachable!();
        }
    }

    #[test]
    fn test_inverted_logical_and() {
        // Simulates the ABC pattern where && is lowered with inverse
        // comparisons:
        //
        //   entry: v_ge = cmp_ge(x, 0); v_lt = cmp_lt(x, 0);
        //          br_if v_lt, merge(v_ge), rhs_block()
        //   rhs_block: v_rhs = cmp_ge(y, 60); br merge(v_rhs)
        //   merge(v_phi): return v_phi
        //
        // v_lt is true ⟹ v_ge is false (short-circuit), so:
        //   v_phi = v_ge && v_rhs
        let sig = FunctionSig {
            params: vec![Type::Int(64), Type::Int(64)],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("inv_and", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let y = fb.param(1);

        let zero = fb.const_int64(0);
        let v_ge = fb.cmp(CmpKind::Ge, x, zero);
        let zero2 = fb.const_int64(0);
        let v_lt = fb.cmp(CmpKind::Lt, x, zero2);

        let rhs_block = fb.create_block();
        let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);

        // br_if v_lt → merge(v_ge), rhs_block()
        fb.br_if(v_lt, merge, &[v_ge], rhs_block, &[]).unwrap();

        fb.switch_to_block(rhs_block);
        let sixty = fb.const_int64(60);
        let v_rhs = fb.cmp(CmpKind::Ge, y, sixty);
        fb.br(merge, &[v_rhs]).unwrap();

        fb.switch_to_block(merge);
        let v_phi = merge_vals[0];
        fb.ret(Some(v_phi));

        let func = fb.build();
        // Build cmp_inv_fids from core module so is_boolean_inverse can detect
        // cmp_ge vs cmp_lt as complementary pairs.
        let core_mod = crate::ir::Module::new("__core__".to_string());
        let reg = &core_mod.runtime_registry;
        let cmp_inv: &[(&str, &str)] = &[
            ("cmp_eq", "cmp_ne"),
            ("cmp_ne", "cmp_eq"),
            ("cmp_lt", "cmp_ge"),
            ("cmp_ge", "cmp_lt"),
            ("cmp_gt", "cmp_le"),
            ("cmp_le", "cmp_gt"),
        ];
        let cmp_inv_fids: HashMap<crate::ir::func::FuncId, crate::ir::func::FuncId> = cmp_inv
            .iter()
            .filter_map(|(a, b)| Some((*reg.get(*a)?, *reg.get(*b)?)))
            .collect();
        let shape =
            structurize_with_cmp_inv_fids(&func, std::collections::HashSet::new(), cmp_inv_fids)
                .unwrap();

        fn find_logical_and(shape: &Shape) -> Option<&Shape> {
            match shape {
                s @ Shape::LogicalAnd { .. } => Some(s),
                Shape::Seq(parts) => parts.iter().find_map(find_logical_and),
                _ => None,
            }
        }

        let la = find_logical_and(&shape).expect("Expected LogicalAnd in shape");
        if let Shape::LogicalAnd {
            cond: la_cond,
            phi,
            rhs,
            ..
        } = la
        {
            assert_eq!(
                *la_cond, v_ge,
                "cond should be the v_ge (inverse of BrIf condition)"
            );
            assert_eq!(*phi, v_phi);
            assert_eq!(*rhs, v_rhs);
        } else {
            unreachable!();
        }
    }

    #[test]
    fn test_inverted_logical_or() {
        // Simulates an inverted OR where BrIf uses cond but else branch
        // assigns !cond (always true when cond is false):
        //
        //   entry: v_lt = cmp.lt(x, 0); v_ge = cmp.ge(x, 0);
        //          br_if v_lt, rhs_block(), merge(v_ge)
        //   rhs_block: v_rhs = cmp.ge(y, 60); br merge(v_rhs)
        //   merge(v_phi): return v_phi
        //
        // v_lt is false ⟹ v_ge is true (short-circuit), so:
        //   v_phi = v_ge || v_rhs
        let sig = FunctionSig {
            params: vec![Type::Int(64), Type::Int(64)],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("inv_or", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let y = fb.param(1);

        let zero = fb.const_int64(0);
        let v_lt = fb.cmp(CmpKind::Lt, x, zero);
        let zero2 = fb.const_int64(0);
        let v_ge = fb.cmp(CmpKind::Ge, x, zero2);

        let rhs_block = fb.create_block();
        let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);

        // br_if v_lt → rhs_block(), merge(v_ge)
        fb.br_if(v_lt, rhs_block, &[], merge, &[v_ge]).unwrap();

        fb.switch_to_block(rhs_block);
        let sixty = fb.const_int64(60);
        let v_rhs = fb.cmp(CmpKind::Ge, y, sixty);
        fb.br(merge, &[v_rhs]).unwrap();

        fb.switch_to_block(merge);
        let v_phi = merge_vals[0];
        fb.ret(Some(v_phi));

        let func = fb.build();
        // Build cmp_inv_fids so is_boolean_inverse detects cmp_ge vs cmp_lt.
        let core_mod = crate::ir::Module::new("__core__".to_string());
        let reg = &core_mod.runtime_registry;
        let cmp_inv: &[(&str, &str)] = &[
            ("cmp_eq", "cmp_ne"),
            ("cmp_ne", "cmp_eq"),
            ("cmp_lt", "cmp_ge"),
            ("cmp_ge", "cmp_lt"),
            ("cmp_gt", "cmp_le"),
            ("cmp_le", "cmp_gt"),
        ];
        let cmp_inv_fids: HashMap<crate::ir::func::FuncId, crate::ir::func::FuncId> = cmp_inv
            .iter()
            .filter_map(|(a, b)| Some((*reg.get(*a)?, *reg.get(*b)?)))
            .collect();
        let shape =
            structurize_with_cmp_inv_fids(&func, std::collections::HashSet::new(), cmp_inv_fids)
                .unwrap();

        fn find_logical_or(shape: &Shape) -> Option<&Shape> {
            match shape {
                s @ Shape::LogicalOr { .. } => Some(s),
                Shape::Seq(parts) => parts.iter().find_map(find_logical_or),
                _ => None,
            }
        }

        let lo = find_logical_or(&shape).expect("Expected LogicalOr in shape");
        if let Shape::LogicalOr {
            cond: lo_cond,
            phi,
            rhs,
            ..
        } = lo
        {
            assert_eq!(
                *lo_cond, v_ge,
                "cond should be v_ge (inverse of BrIf condition)"
            );
            assert_eq!(*phi, v_phi);
            assert_eq!(*rhs, v_rhs);
        } else {
            unreachable!();
        }
    }

    #[test]
    fn test_inverted_logical_and_with_not() {
        // Same as inverted AND but using Not(v) instead of inverse Cmp:
        //
        //   entry: v_bool = cmp.ge(x, 0); v_not = not(v_bool);
        //          br_if v_not, merge(v_bool), rhs_block()
        //   rhs_block: v_rhs = ...; br merge(v_rhs)
        //   merge(v_phi): return v_phi
        //
        //   v_phi = v_bool && v_rhs
        let sig = FunctionSig {
            params: vec![Type::Int(64), Type::Int(64)],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "inv_and_not",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let x = fb.param(0);
        let y = fb.param(1);

        let zero = fb.const_int64(0);
        let v_bool = fb.cmp(CmpKind::Ge, x, zero);
        let v_not = fb.not(v_bool);

        let rhs_block = fb.create_block();
        let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);

        fb.br_if(v_not, merge, &[v_bool], rhs_block, &[]).unwrap();

        fb.switch_to_block(rhs_block);
        let sixty = fb.const_int64(60);
        let v_rhs = fb.cmp(CmpKind::Ge, y, sixty);
        fb.br(merge, &[v_rhs]).unwrap();

        fb.switch_to_block(merge);
        let v_phi = merge_vals[0];
        fb.ret(Some(v_phi));

        let func = fb.build();
        // Provide not_fids so structurize can detect `not(v)` patterns in BrIf.
        let core_mod = crate::ir::Module::new("__core__".to_string());
        let not_fids: std::collections::HashSet<crate::ir::func::FuncId> = core_mod
            .runtime_registry
            .iter()
            .filter(|(name, _)| name.starts_with("not_"))
            .map(|(_, &fid)| fid)
            .collect();
        let shape = structurize_with_not_fids(&func, not_fids).unwrap();

        fn find_logical_and(shape: &Shape) -> Option<&Shape> {
            match shape {
                s @ Shape::LogicalAnd { .. } => Some(s),
                Shape::Seq(parts) => parts.iter().find_map(find_logical_and),
                _ => None,
            }
        }

        let la = find_logical_and(&shape).expect("Expected LogicalAnd in shape");
        if let Shape::LogicalAnd { cond: la_cond, .. } = la {
            assert_eq!(*la_cond, v_bool, "cond should be v_bool (inner of Not)");
        } else {
            unreachable!();
        }
    }

    #[test]
    fn test_loop_exit_with_instructions() {
        // Tests that when a block inside a loop branches to an exit block
        // that has non-terminator instructions, those instructions are
        // emitted before the break (not silently dropped).
        //
        //   entry:     br header
        //   header:    br_if cond, body, exit
        //   body:      br_if inner_cond, exit_path, header
        //   exit_path: <store instruction>; br exit
        //   exit:      return
        //
        // exit_path has a store that must execute before the loop exits.
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "loop_exit_insts",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);
        let inner_cond = fb.param(1);

        let header = fb.create_block();
        let body = fb.create_block();
        let exit_path = fb.create_block();
        let exit = fb.create_block();

        // entry → header
        fb.br(header, &[]).unwrap();

        // header: br_if cond, body, exit
        fb.switch_to_block(header);
        fb.br_if(cond, body, &[], exit, &[]).unwrap();

        // body: br_if inner_cond, exit_path, header
        fb.switch_to_block(body);
        fb.br_if(inner_cond, exit_path, &[], header, &[]).unwrap();

        // exit_path: store something, then br exit
        fb.switch_to_block(exit_path);
        let ptr = fb.alloc(Type::Int(64));
        let val = fb.const_int64(42);
        fb.store(ptr, val);
        fb.br(exit, &[]).unwrap();

        // exit: return
        fb.switch_to_block(exit);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        // The exit_path block comes right before a break.
        let expected = Shape::Seq(vec![Shape::Block(exit_path), Shape::Break(None)]);
        assert!(all(&shape).contains(&&expected), "{shape:?}");
    }

    // -----------------------------------------------------------------------
    // Regression tests for bug fixes
    // -----------------------------------------------------------------------

    // Regression: 1b0fcf1 — switch cases must capture trailing merge assigns
    // (block argument assignments when falling through to the merge block).
    #[test]
    fn test_switch_trailing_merge_assigns() {
        // entry: switch(val) { case 0 → case0, case 1 → case1, default → default_blk }
        // case0:       v1 = const 10; br merge(v1)
        // case1:       v2 = const 20; br merge(v2)
        // default_blk: v3 = const 30; br merge(v3)
        // merge(v_phi): return v_phi
        use crate::ir::value::Constant;

        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "switch_trailing",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let val = fb.param(0);

        let case0 = fb.create_block();
        let case1 = fb.create_block();
        let default_blk = fb.create_block();
        let (merge, merge_vals) = fb.create_block_with_params(&[Type::Int(64)]);

        fb.switch(
            val,
            vec![
                (Constant::Int(0), case0, vec![]),
                (Constant::Int(1), case1, vec![]),
            ],
            (default_blk, vec![]),
        )
        .unwrap();

        fb.switch_to_block(case0);
        let v1 = fb.const_int64(10);
        fb.br(merge, &[v1]).unwrap();

        fb.switch_to_block(case1);
        let v2 = fb.const_int64(20);
        fb.br(merge, &[v2]).unwrap();

        fb.switch_to_block(default_blk);
        let v3 = fb.const_int64(30);
        fb.br(merge, &[v3]).unwrap();

        fb.switch_to_block(merge);
        let v_phi = merge_vals[0];
        fb.ret(Some(v_phi));

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        let all = all(&shape);
        let Some(Shape::Switch {
            cases,
            default_body,
            ..
        }) = all.iter().find(|s| matches!(s, Shape::Switch { .. }))
        else {
            panic!("expected Switch in {shape:?}")
        };
        let gives = |block, value| Shape::Seq(vec![Shape::Block(block), assign(v_phi, value)]);
        assert_eq!(cases[0].body, gives(case0, v1));
        assert_eq!(cases[1].body, gives(case1, v2));
        assert_eq!(**default_body, gives(default_blk, v3));
    }

    // Regression: 4345260 — loop_exit_shape must not greedily consume blocks
    // that are also reachable from the normal loop exit path.
    #[test]
    fn test_loop_exit_not_greedy() {
        // Setup: loop with two exit paths that converge on a shared post-loop block.
        //
        //   entry:     br header
        //   header:    br_if cond, body, post_loop   (normal exit)
        //   body:      br_if inner, exit_prep, header
        //   exit_prep: <store>; br post_loop          (break exit path)
        //   post_loop: <some work>; return
        //
        // Both the normal exit (header→post_loop) and the break exit
        // (exit_prep→post_loop) converge on post_loop.
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Bool],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "not_greedy",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);
        let inner = fb.param(1);

        let header = fb.create_block();
        let body = fb.create_block();
        let exit_prep = fb.create_block();
        let post_loop = fb.create_block();

        fb.br(header, &[]).unwrap();

        fb.switch_to_block(header);
        fb.br_if(cond, body, &[], post_loop, &[]).unwrap();

        fb.switch_to_block(body);
        fb.br_if(inner, exit_prep, &[], header, &[]).unwrap();

        fb.switch_to_block(exit_prep);
        let ptr = fb.alloc(Type::Int(64));
        let val = fb.const_int64(99);
        fb.store(ptr, val);
        fb.br(post_loop, &[]).unwrap();

        fb.switch_to_block(post_loop);
        let result = fb.const_int64(42);
        fb.ret(Some(result));

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        // post_loop is written after the loop, not in its break path.
        let Shape::Seq(parts) = &shape else {
            panic!("expected Seq, got {shape:?}")
        };
        assert_eq!(parts.last(), Some(&Shape::Block(post_loop)), "{shape:?}");
        let written = all(&shape)
            .into_iter()
            .filter(|s| **s == Shape::Block(post_loop))
            .count();
        assert_eq!(written, 1, "{shape:?}");
    }

    #[test]
    fn test_brif_self_loop_back_edge_assigns() {
        // GML `repeat(N)` style: header branches back to *itself* via BrIf.
        // Back-edge assigns (counter decrement) must be captured even though
        // the back edge comes from a BrIf, not a plain Br.
        //
        //   entry:    count_init = 3; br header(count_init)
        //   header(count): count' = count - 1
        //                  cond = count' > 0
        //                  br_if cond, header(count'), exit    ← self-loop
        //   exit:     ret
        //
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "repeat_loop",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );

        let (header, header_vals) = fb.create_block_with_params(&[Type::Float(64)]);
        let exit = fb.create_block();

        let count_init = fb.const_float(3.0);
        fb.br(header, &[count_init]).unwrap();

        fb.switch_to_block(header);
        let count = header_vals[0];
        let one = fb.const_float(1.0);
        let count_next = fb.sub(count, one).unwrap();
        let zero = fb.const_float(0.0);
        let cond = fb.cmp(CmpKind::Gt, count_next, zero);
        fb.br_if(cond, header, &[count_next], exit, &[]).unwrap();

        fb.switch_to_block(exit);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        // The body of the loop is the counter decrement.
        let all = all(&shape);
        let Some(Shape::WhileLoop { body, .. }) =
            all.iter().find(|s| matches!(s, Shape::WhileLoop { .. }))
        else {
            panic!("expected WhileLoop in {shape:?}")
        };
        assert_eq!(**body, assign(count, count_next));
    }

    #[test]
    fn test_empty_implicit_return_block_as_exit() {
        // A function where one branch ends in an empty block whose
        // terminator is the builder's default `Return(None)`.
        //
        //   entry:     br_if cond, then_block, else_block
        //   then_block: ret None   (explicit return)
        //   else_block: (empty — default Return(None) terminator)
        //
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "implicit_exit",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);

        let then_block = fb.create_block();
        let else_block = fb.create_block();

        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        fb.switch_to_block(then_block);
        fb.ret(None);

        fb.switch_to_block(else_block);
        // Intentionally empty — no ret, no successors.

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        // Must produce an IfElse — both branches are recognized as exits.
        fn has_if_else(shape: &Shape) -> bool {
            match shape {
                Shape::IfElse { .. } => true,
                Shape::Seq(parts) => parts.iter().any(has_if_else),
                _ => false,
            }
        }
        assert!(
            has_if_else(&shape),
            "expected IfElse for if/implicit-return pattern, got: {shape:?}"
        );
    }

    #[test]
    fn test_switch_shared_target() {
        // Two cases with the same target are one case with two values.
        //
        //   entry: switch(val) {
        //     case "A" → shared_block, case "B" → shared_block,
        //     case "C" → other_block, default → default_blk
        //   }
        //   shared_block, other_block, default_blk: br merge
        //   merge: return
        use crate::ir::value::Constant;

        let sig = FunctionSig {
            params: vec![Type::Value],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "switch_fallthrough",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let val = fb.param(0);

        let shared_block = fb.create_block();
        let other_block = fb.create_block();
        let default_blk = fb.create_block();
        let merge = fb.create_block();

        fb.switch(
            val,
            vec![
                (Constant::String("A".into()), shared_block, vec![]),
                (Constant::String("B".into()), shared_block, vec![]),
                (Constant::String("C".into()), other_block, vec![]),
            ],
            (default_blk, vec![]),
        )
        .unwrap();

        fb.switch_to_block(shared_block);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(other_block);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(default_blk);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        fb.ret(None);

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        let all = all(&shape);
        let Some(Shape::Switch { cases, .. }) =
            all.iter().find(|s| matches!(s, Shape::Switch { .. }))
        else {
            panic!("expected Switch in {shape:?}")
        };
        let constants = |values: &[&str]| -> Vec<Constant> {
            values
                .iter()
                .map(|v| Constant::String(v.to_string()))
                .collect()
        };
        assert_eq!(
            *cases,
            vec![
                SwitchCase {
                    values: constants(&["A", "B"]),
                    body: Shape::Block(shared_block),
                },
                SwitchCase {
                    values: constants(&["C"]),
                    body: Shape::Block(other_block),
                },
            ]
        );
    }

    /// The block that two breaks of a general loop lead to follows the loop.
    ///
    /// CFG:
    ///   entry → header(BrIf → A, B)  [both in loop body]
    ///   A(BrIf → B, exit)            [B in loop, exit outside]
    ///   B(BrIf → header, exit)       [back-edge + exit]
    ///   exit → return
    #[test]
    fn general_loop_exit_not_consumed_by_merge() {
        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "loop_exit_test",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let param = fb.param(0);

        let header = fb.create_block();
        let block_a = fb.create_block();
        let block_b = fb.create_block();
        let exit = fb.create_block();

        // entry → header
        fb.br(header, &[]).unwrap();

        // header: BrIf → A, B (both in loop body)
        fb.switch_to_block(header);
        let cond = fb.cmp(CmpKind::Eq, param, param);
        fb.br_if(cond, block_a, &[], block_b, &[]).unwrap();

        // A: BrIf → B (in loop), exit (outside loop)
        fb.switch_to_block(block_a);
        let c2 = fb.cmp(CmpKind::Ne, param, param);
        fb.br_if(c2, block_b, &[], exit, &[]).unwrap();

        // B: BrIf → header (back-edge), exit
        fb.switch_to_block(block_b);
        let c3 = fb.cmp(CmpKind::Eq, param, param);
        fb.br_if(c3, header, &[], exit, &[]).unwrap();

        // exit: return param
        fb.switch_to_block(exit);
        fb.ret(Some(param));

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        let Shape::Seq(parts) = &shape else {
            panic!("expected Seq, got {shape:?}")
        };
        assert!(
            parts.iter().any(|p| matches!(p, Shape::Loop { .. })),
            "{shape:?}"
        );
        assert_eq!(parts.last(), Some(&Shape::Block(exit)), "{shape:?}");
    }

    /// A loop exit that has instructions and ends in a conditional branch starts
    /// the code after the loop: both of its arms must be emitted after the loop.
    #[test]
    fn loop_exit_that_branches_keeps_the_code_after_the_loop() {
        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "branching_exit",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let param = fb.param(0);

        let header = fb.create_block();
        let first = fb.create_block();
        let second = fb.create_block();
        let (join, joined) = fb.create_block_with_params(&[Type::Bool]);
        let back = fb.create_block();
        let exit = fb.create_block();
        let after_true = fb.create_block();
        let after_false = fb.create_block();

        fb.br(header, &[]).unwrap();

        // header: a condition that takes two blocks to compute.
        fb.switch_to_block(header);
        let c = fb.cmp(CmpKind::Eq, param, param);
        fb.br_if(c, first, &[], second, &[]).unwrap();
        fb.switch_to_block(first);
        let a = fb.cmp(CmpKind::Ne, param, param);
        fb.br(join, &[a]).unwrap();
        fb.switch_to_block(second);
        let b = fb.const_bool(false);
        fb.br(join, &[b]).unwrap();

        // join: back to the header, or out of the loop.
        fb.switch_to_block(join);
        fb.br_if(joined[0], back, &[], exit, &[]).unwrap();
        fb.switch_to_block(back);
        fb.br(header, &[]).unwrap();

        // exit: has an instruction and branches again.
        fb.switch_to_block(exit);
        let d = fb.cmp(CmpKind::Lt, param, param);
        fb.br_if(d, after_true, &[], after_false, &[]).unwrap();
        fb.switch_to_block(after_true);
        fb.ret(Some(param));
        fb.switch_to_block(after_false);
        fb.ret(Some(param));

        let func = fb.build();
        let shape = structurize(&func).unwrap();

        for block in [exit, after_true, after_false] {
            assert!(
                all(&shape).contains(&&Shape::Block(block)),
                "{block:?} is missing from {shape:?}"
            );
        }
    }
}
