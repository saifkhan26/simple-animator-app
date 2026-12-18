//! Configurable keyboard shortcuts.
//!
//! Defaults are concentrated on the left side of QWERTY so a tablet user can
//! operate them with their non-dominant hand without lifting the pen.
//!
//! `ShortcutMap` is serialised to TOML in the user's config directory so
//! rebinds persist across runs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::input::button_drag::ButtonDrag;
use crate::input::pie::{parse_wedges, wedges_text, PieId, Wedges, PIE_NAME_MAX};

#[derive(Clone, Copy, Eq, PartialEq, Hash, Ord, PartialOrd, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Pick pen slot 1. The name is from when it was the pencil, kept so a
    /// `shortcuts.toml` that binds it still binds the same slot.
    ToolPencil,
    /// Pick pen slot 2, which was the ink.
    ToolInk,
    /// Pick pen slots 3 to 6. Unbound by default.
    ToolPen3,
    ToolPen4,
    ToolPen5,
    ToolPen6,
    /// The next pen slot along the row, or the one before, round at the
    /// ends; from another tool, back to the pen used last.
    PenNext,
    PenPrev,
    /// Back to the pen slot used before this one. Unbound by default.
    PenSwap,
    ToolEraser,
    ToolFill,
    /// Retired — the in-canvas eyedropper was folded into `PickScreenColor`.
    /// Kept so a `shortcuts.toml` written before the merge still deserializes;
    /// `load` strips it. Not in [`Action::ALL`], so it never reaches the UI.
    ToolColorPicker,
    PickScreenColor,
    ToolShape,
    ToolTracker,
    ToolLasso,
    ToolPerspective,
    ToolLiquify,
    TogglePerspectiveGrid,
    TogglePerspectiveSnap,
    /// Make the next visible perspective grid the active one — the one
    /// strokes snap to.
    PerspectiveNextGrid,
    PlayPause,
    /// Play / Pause, the pause staying on the frame it reached instead of
    /// going back to where playback started.
    PlayPauseHere,
    FramePrev,
    FrameNext,
    KeyJumpPrev,
    KeyJumpNext,
    FrameAdd,
    FrameDuplicate,
    FrameDelete,
    /// Insert the step size's worth of frames before the playhead, on every
    /// layer. Unbound by default.
    FrameInsertBefore,
    OnionToggle,
    LayerAdd,
    LayerDelete,
    LayerGroup,
    LayerUngroup,
    LayerToggleVisible,
    LayerLast,
    /// Step the active layer one row up / down the Layers panel. Stops at the
    /// ends, like the key jumps, so holding the key never wraps around.
    LayerSelectAbove,
    LayerSelectBelow,
    LayerSelectTop,
    LayerSelectBottom,
    /// Reorder: swap the active layer with the one above / below it.
    LayerMoveUp,
    LayerMoveDown,
    /// Select the Nth layer counting down from the top of the Layers panel.
    LayerPick1,
    LayerPick2,
    LayerPick3,
    LayerPick4,
    LayerPick5,
    LayerPick6,
    LayerPick7,
    LayerPick8,
    LayerPick9,
    /// Arm the layer pick: the next press on the canvas makes the topmost
    /// layer with ink under it the active one. Unbound by default.
    PickLayer,
    FadeOthersToggle,
    /// Pin the colour wheel (see `AppState::set_wheel_pinned`). Unbound.
    WheelPinToggle,
    LayerClipToggle,
    LayerAlphaLockToggle,
    /// Rename the active layer in the Layers panel, as a double-click on its
    /// name does.
    LayerRename,
    /// Link the active layer's key jumps to the nearest drawing layer below
    /// it, or unlink when it already is. Unbound by default.
    LayerKeyLinkBelow,
    KeyBlank,
    KeyCopy,
    /// A blank drawing in the middle of the gap to the next drawing, on
    /// every selected layer (`AppState::insert_inbetween_here`).
    KeyInbetween,
    Hold,
    SizeDown,
    SizeUp,
    /// Swap to the brush size drawn at last, and back. Unbound by default.
    SizeSwap,
    /// Turn the active pen's Stabilizer on, or back to the smoothing it had.
    StabilizerToggle,
    /// Step the active pen's smoothing on: None, Basic, Weighted, Stabilizer.
    SmoothingCycle,
    Undo,
    Redo,
    ClearCell,
    PasteImage,
    /// Retired with the checker backdrop. Kept so a `shortcuts.toml` that
    /// binds it still reads; `parse` strips it. Not in [`Action::ALL`].
    ToggleCheckerBg,
    TogglePanels,
    ToggleMiniTimeline,
    /// Swap what Shift holds a drag to between the canvas's axes and the
    /// screen's. Unbound by default.
    ToggleLockAxes,
    ZoomReset,
    PanReset,
    RotateReset,
    FlipHorizontal,
    FlipVertical,
    /// Symmetry drawing: strokes paint their mirror image across the upright
    /// axis, and across the level one. Session only, never in the file.
    SymmetryLeftRight,
    SymmetryTopBottom,
    /// Radial copies about the axis centre. Unbound by default.
    SymmetryRadial,
    /// The axis back on the canvas centre, upright. Unbound by default.
    SymmetryReset,
    /// Open the Symmetrize window. Unbound by default.
    Symmetrize,
    // The art itself: the selection, or the drawing. Unbound by default.
    ArtFlipH,
    ArtFlipV,
    ArtRotateCw,
    ArtRotateCcw,
    ArtRotate180,
    // Drawing (cell) clipboard — one layer's drawing at one frame.
    CellCut,
    CellCopy,
    CellPaste,
    // Pixel selection (lasso).
    SelectionCut,
    SelectionCopy,
    SelectionPaste,
    SelectionDelete,
    SelectionDeselect,
    SelectAll,
    SelectInvert,
    SelectionFill,
    // Selection modes (modifier-only binds: held as a selection drag starts).
    SelModeAdd,
    SelModeSubtract,
    SelModeIntersect,
    // The Fill tool's lasso, the same way: held as its outline is drawn or
    // closed, on the selection modes' combos, which only the Lasso reads.
    FillLassoErase,
    FillLassoEnclose,
    FillPolygonSnap,
    // Pressed partway through a shape, a selection box or the camera box:
    // slide it along under the pointer, or grow it from where it was pressed
    // as its middle. Held like the others, but read only mid-drag.
    ShapeMove,
    ShapeCentre,
    // Timeline tracks: the drawings selected there.
    TrackClear,
    TrackCloseGap,
    /// Play the selected drawings backwards. Unbound by default.
    TrackReverse,
    /// Forward, then back to the start (`A B C D C B A`). Unbound by default.
    TrackSwing,
    /// Hold each of the selected drawings for 1, 2 or 3 frames, the later
    /// ones sliding. Unbound by default.
    TrackOnes,
    TrackTwos,
    TrackThrees,
    /// Open the Replace color window. Unbound by default.
    ReplaceColor,
    /// Give each picked drawing that shares its drawing with another key
    /// one of its own. Unbound by default.
    TrackUnlink,
    SaveProject,
    SaveProjectAs,
    OpenProject,
    /// File → Copy frame to clipboard. Unbound by default.
    CopyFrame,
    // Canvas drag gestures: held as a canvas drag starts — a key, bare
    // modifiers, or both. The names predate the key option and stay, so old
    // shortcut files keep loading.
    CanvasZoom,
    CanvasPan,
    CanvasRotate,
    // The button-drag modes, held the same way. Unbound until the user picks
    // a key.
    HoldToolAdjust,
    HoldScrub,
    HoldFlip,
    HoldSwatchPie,
    // Layer transform editing.
    LayerTransformToggle,
    TransformKeyAdd,
    TransformKeyDelete,
    // Camera.
    CameraEditToggle,
    CameraBoxToggle,
    CameraKeyAdd,
    CameraKeyDelete,
    CameraLookThrough,
    CameraKeyPrev,
    CameraKeyNext,
    // Pie menus: each opens its pie at the pen (see `input::pie`).
    PieTools,
    PieTiming,
    PieLayers,
    PieSelection,
    PieTransform,
    PieView,
    PieAids,
    PiePicked,
    PieToolOptions,
    PieSizes,
    PieCustom1,
    PieCustom2,
    PieCustom3,
    PieCustom4,
    PieCustom5,
    PieCustom6,
    PieCustom7,
    PieCustom8,
    PieCustom9,
    PieCustom10,
    PieCustom11,
    PieCustom12,
    PieCustom13,
    PieCustom14,
    PieCustom15,
    PieCustom16,
    // The tools' modes and switches, which the Tool options pie holds. Bound
    // to nothing by default.
    ShapeLine,
    ShapeRect,
    ShapeEllipse,
    LassoFreehand,
    LassoRect,
    LassoEllipse,
    LassoWand,
    FillBucket,
    FillLasso,
    FillEncloseToggle,
    LiquifyPush,
    LiquifySmooth,
    AliasedToggle,
    SmoothingNone,
    SmoothingBasic,
    SmoothingWeighted,
    SmoothingStabilizer,
    SelectionGrow,
    SelectionShrink,
    SelectionFeather,
    LayerNewCleanup,
    GuideOnePoint,
    GuideTwoPoint,
    GuideSquare,
    GuideIsometric,
    GuideRuler,
    GuideParallel,
    GuidePoint,
    GuideEllipse,
    // Options otherwise set in a panel: the active guide's settings, the
    // onion, the active layer's row, the timeline, the view and camera.
    GuideVisibleToggle,
    GuideLockToggle,
    GuideMagnetToggle,
    GuideHorizonToggle,
    GuideExtendToggle,
    GuideFillCanvasToggle,
    GuideInfiniteToggle,
    GuideDiagonalsToggle,
    GuideCentreLinesToggle,
    GuideRingsToggle,
    GuideInfiniteRulerToggle,
    GuideKeyAdd,
    GuideKeyDelete,
    GuideResetShape,
    GuideDuplicate,
    GuideRemove,
    OnionByKeysToggle,
    OnionMoreBefore,
    OnionFewerBefore,
    OnionMoreAfter,
    OnionFewerAfter,
    LoopToggle,
    StepOnes,
    StepTwos,
    StepThrees,
    AutoKeyDrawToggle,
    AutoKeyTransformToggle,
    LayerLockToggle,
    LayerReferenceToggle,
    LayerBlendNext,
    LayerBlendNormal,
    LayerBlendMultiply,
    LayerOpacityUp,
    LayerOpacityDown,
    CameraGuideToggle,
    DimOutsideCameraToggle,
    LayerBoundsToggle,
    LockBrushToViewToggle,
    TintOutsideToggle,
    // Jumps of the playhead: the scene's ends and the loop's start.
    GoToFirstFrame,
    GoToLastFrame,
    GoToLoopStart,
    // The loop range, at the playhead or round the drawings picked in the
    // Timeline (see `app::loop_range`).
    LoopStartHere,
    LoopEndHere,
    LoopPicked,
    LoopWhole,
    /// The active layer's copy just above it, its drawings copied (sharing
    /// pixels until drawn on).
    LayerDuplicate,
    /// The Layers panel's Merge layer down.
    LayerMergeDown,
    /// Pin the active layer's drawing on this frame as an onion ghost, or
    /// unpin it.
    OnionPinFrame,
    // The Fill tool's switches from its panel.
    FillAllVisibleToggle,
    FillBehindToggle,
    FillBoilToggle,
    // File ▸ Blender.
    BlenderPerspective,
    BlenderFrameToBackground,
    BlenderFramesToBackground,
    /// The last grab once more, without the dialog.
    BlenderGrabAgain,
    /// The active grid as a camera in Blender.
    BlenderSendPerspective,
}

impl Action {
    pub const ALL: &'static [Action] = &[
        Action::ToolPencil,
        Action::ToolInk,
        Action::ToolPen3,
        Action::ToolPen4,
        Action::ToolPen5,
        Action::ToolPen6,
        Action::PenNext,
        Action::PenPrev,
        Action::PenSwap,
        Action::ToolEraser,
        Action::ToolFill,
        Action::PickScreenColor,
        Action::ToolShape,
        Action::ToolTracker,
        Action::ToolLasso,
        Action::ToolPerspective,
        Action::ToolLiquify,
        Action::TogglePerspectiveGrid,
        Action::TogglePerspectiveSnap,
        Action::PerspectiveNextGrid,
        Action::PlayPause,
        Action::PlayPauseHere,
        Action::FramePrev,
        Action::FrameNext,
        Action::KeyJumpPrev,
        Action::KeyJumpNext,
        Action::GoToFirstFrame,
        Action::GoToLastFrame,
        Action::GoToLoopStart,
        Action::LoopStartHere,
        Action::LoopEndHere,
        Action::LoopPicked,
        Action::LoopWhole,
        Action::FrameAdd,
        Action::FrameDuplicate,
        Action::FrameDelete,
        Action::FrameInsertBefore,
        Action::LayerAdd,
        Action::LayerDuplicate,
        Action::LayerDelete,
        Action::LayerGroup,
        Action::LayerUngroup,
        Action::LayerMergeDown,
        Action::LayerToggleVisible,
        Action::LayerLast,
        Action::LayerSelectAbove,
        Action::LayerSelectBelow,
        Action::LayerSelectTop,
        Action::LayerSelectBottom,
        Action::LayerMoveUp,
        Action::LayerMoveDown,
        Action::LayerPick1,
        Action::LayerPick2,
        Action::LayerPick3,
        Action::LayerPick4,
        Action::LayerPick5,
        Action::LayerPick6,
        Action::LayerPick7,
        Action::LayerPick8,
        Action::LayerPick9,
        Action::PickLayer,
        Action::FadeOthersToggle,
        Action::WheelPinToggle,
        Action::LayerClipToggle,
        Action::LayerAlphaLockToggle,
        Action::LayerRename,
        Action::LayerKeyLinkBelow,
        Action::KeyBlank,
        Action::KeyCopy,
        Action::KeyInbetween,
        Action::Hold,
        Action::SizeDown,
        Action::SizeUp,
        Action::SizeSwap,
        Action::StabilizerToggle,
        Action::SmoothingCycle,
        Action::Undo,
        Action::Redo,
        Action::ClearCell,
        Action::PasteImage,
        Action::TogglePanels,
        Action::ToggleMiniTimeline,
        Action::ToggleLockAxes,
        Action::ZoomReset,
        Action::PanReset,
        Action::RotateReset,
        Action::FlipHorizontal,
        Action::FlipVertical,
        Action::SymmetryLeftRight,
        Action::SymmetryTopBottom,
        Action::SymmetryRadial,
        Action::SymmetryReset,
        Action::Symmetrize,
        Action::ArtFlipH,
        Action::ArtFlipV,
        Action::ArtRotateCw,
        Action::ArtRotateCcw,
        Action::ArtRotate180,
        Action::CellCut,
        Action::CellCopy,
        Action::CellPaste,
        Action::SelectionCut,
        Action::SelectionCopy,
        Action::SelectionPaste,
        Action::SelectionDelete,
        Action::SelectionDeselect,
        Action::SelectAll,
        Action::SelectInvert,
        Action::SelectionFill,
        Action::SelModeAdd,
        Action::SelModeSubtract,
        Action::SelModeIntersect,
        Action::FillLassoErase,
        Action::FillLassoEnclose,
        Action::FillPolygonSnap,
        Action::ShapeMove,
        Action::ShapeCentre,
        Action::TrackClear,
        Action::TrackCloseGap,
        Action::TrackReverse,
        Action::TrackSwing,
        Action::TrackOnes,
        Action::TrackTwos,
        Action::TrackThrees,
        Action::ReplaceColor,
        Action::TrackUnlink,
        Action::SaveProject,
        Action::SaveProjectAs,
        Action::OpenProject,
        Action::CopyFrame,
        Action::BlenderPerspective,
        Action::BlenderFrameToBackground,
        Action::BlenderFramesToBackground,
        Action::BlenderGrabAgain,
        Action::BlenderSendPerspective,
        Action::CanvasZoom,
        Action::CanvasPan,
        Action::CanvasRotate,
        Action::HoldToolAdjust,
        Action::HoldScrub,
        Action::HoldFlip,
        Action::HoldSwatchPie,
        Action::LayerTransformToggle,
        Action::TransformKeyAdd,
        Action::TransformKeyDelete,
        Action::CameraEditToggle,
        Action::CameraBoxToggle,
        Action::CameraKeyAdd,
        Action::CameraKeyDelete,
        Action::CameraLookThrough,
        Action::CameraKeyPrev,
        Action::CameraKeyNext,
        Action::PieTools,
        Action::PieTiming,
        Action::PieLayers,
        Action::PieSelection,
        Action::PieTransform,
        Action::PieView,
        Action::PieAids,
        Action::PiePicked,
        Action::PieToolOptions,
        Action::PieSizes,
        Action::PieCustom1,
        Action::PieCustom2,
        Action::PieCustom3,
        Action::PieCustom4,
        Action::PieCustom5,
        Action::PieCustom6,
        Action::PieCustom7,
        Action::PieCustom8,
        Action::PieCustom9,
        Action::PieCustom10,
        Action::PieCustom11,
        Action::PieCustom12,
        Action::PieCustom13,
        Action::PieCustom14,
        Action::PieCustom15,
        Action::PieCustom16,
        Action::ShapeLine,
        Action::ShapeRect,
        Action::ShapeEllipse,
        Action::LassoFreehand,
        Action::LassoRect,
        Action::LassoEllipse,
        Action::LassoWand,
        Action::FillBucket,
        Action::FillLasso,
        Action::FillEncloseToggle,
        Action::FillAllVisibleToggle,
        Action::FillBehindToggle,
        Action::FillBoilToggle,
        Action::LiquifyPush,
        Action::LiquifySmooth,
        Action::AliasedToggle,
        Action::SmoothingNone,
        Action::SmoothingBasic,
        Action::SmoothingWeighted,
        Action::SmoothingStabilizer,
        Action::SelectionGrow,
        Action::SelectionShrink,
        Action::SelectionFeather,
        Action::LayerNewCleanup,
        Action::GuideOnePoint,
        Action::GuideTwoPoint,
        Action::GuideSquare,
        Action::GuideIsometric,
        Action::GuideRuler,
        Action::GuideParallel,
        Action::GuidePoint,
        Action::GuideEllipse,
        Action::GuideVisibleToggle,
        Action::GuideLockToggle,
        Action::GuideMagnetToggle,
        Action::GuideHorizonToggle,
        Action::GuideExtendToggle,
        Action::GuideFillCanvasToggle,
        Action::GuideInfiniteToggle,
        Action::GuideDiagonalsToggle,
        Action::GuideCentreLinesToggle,
        Action::GuideRingsToggle,
        Action::GuideInfiniteRulerToggle,
        Action::GuideKeyAdd,
        Action::GuideKeyDelete,
        Action::GuideResetShape,
        Action::GuideDuplicate,
        Action::GuideRemove,
        // Listed with the onion's other actions, where it is looked for.
        Action::OnionToggle,
        Action::OnionByKeysToggle,
        Action::OnionMoreBefore,
        Action::OnionFewerBefore,
        Action::OnionMoreAfter,
        Action::OnionFewerAfter,
        Action::OnionPinFrame,
        Action::LoopToggle,
        Action::StepOnes,
        Action::StepTwos,
        Action::StepThrees,
        Action::AutoKeyDrawToggle,
        Action::AutoKeyTransformToggle,
        Action::LayerLockToggle,
        Action::LayerReferenceToggle,
        Action::LayerBlendNext,
        Action::LayerBlendNormal,
        Action::LayerBlendMultiply,
        Action::LayerOpacityUp,
        Action::LayerOpacityDown,
        Action::CameraGuideToggle,
        Action::DimOutsideCameraToggle,
        Action::LayerBoundsToggle,
        Action::LockBrushToViewToggle,
        Action::TintOutsideToggle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Action::ToolPencil => "Tool: pen slot 1",
            Action::ToolInk => "Tool: pen slot 2",
            Action::ToolPen3 => "Tool: pen slot 3",
            Action::ToolPen4 => "Tool: pen slot 4",
            Action::ToolPen5 => "Tool: pen slot 5",
            Action::ToolPen6 => "Tool: pen slot 6",
            Action::PenNext => "Next pen slot",
            Action::PenPrev => "Previous pen slot",
            Action::PenSwap => "Swap to the pen slot used before",
            Action::ToolEraser => "Tool: Eraser",
            Action::ToolFill => "Tool: Fill",
            Action::ToolColorPicker => "Tool: Color picker (retired)",
            Action::PickScreenColor => "Tool: Color picker",
            Action::ToolShape => "Tool: Shape",
            Action::ToolTracker => "Tool: Tracker",
            Action::ToolLasso => "Tool: Lasso select",
            Action::ToolPerspective => "Tool: Perspective grid",
            Action::ToolLiquify => "Tool: Liquify",
            Action::TogglePerspectiveGrid => "Show perspective grids",
            Action::TogglePerspectiveSnap => "Snap strokes to perspective grid",
            Action::PerspectiveNextGrid => "Next perspective grid",
            Action::PlayPause => "Play / Pause (back to the start frame)",
            Action::PlayPauseHere => "Play / Pause where it stops",
            Action::FramePrev => "Previous frame",
            Action::FrameNext => "Next frame",
            Action::KeyJumpPrev => "Previous drawing key",
            Action::KeyJumpNext => "Next drawing key",
            Action::FrameAdd => "Add frame (hold)",
            Action::FrameDuplicate => "Duplicate frame",
            Action::FrameDelete => "Delete frame",
            Action::FrameInsertBefore => "Insert frames before",
            Action::OnionToggle => "Onion: on / off",
            Action::LayerAdd => "Add layer",
            Action::LayerDelete => "Delete layer",
            Action::LayerGroup => "Group selected layers",
            Action::LayerUngroup => "Ungroup",
            Action::LayerToggleVisible => "Toggle layer visibility",
            Action::LayerLast => "Go to last selected layer",
            Action::LayerSelectAbove => "Select layer above",
            Action::LayerSelectBelow => "Select layer below",
            Action::LayerSelectTop => "Select top layer",
            Action::LayerSelectBottom => "Select bottom layer",
            Action::LayerMoveUp => "Move layer up",
            Action::LayerMoveDown => "Move layer down",
            Action::LayerPick1 => "Select layer 1 (from top)",
            Action::LayerPick2 => "Select layer 2 (from top)",
            Action::LayerPick3 => "Select layer 3 (from top)",
            Action::LayerPick4 => "Select layer 4 (from top)",
            Action::LayerPick5 => "Select layer 5 (from top)",
            Action::LayerPick6 => "Select layer 6 (from top)",
            Action::LayerPick7 => "Select layer 7 (from top)",
            Action::LayerPick8 => "Select layer 8 (from top)",
            Action::LayerPick9 => "Select layer 9 (from top)",
            Action::PickLayer => "Pick layer: click it on the canvas",
            Action::FadeOthersToggle => "Fade other layers",
            Action::WheelPinToggle => "Pin the colour wheel (one colour for every tool)",
            Action::LayerClipToggle => "Clip layer to the one below",
            Action::LayerAlphaLockToggle => "Lock layer alpha",
            Action::LayerRename => "Rename layer",
            Action::LayerKeyLinkBelow => "Toggle key link to layer below",
            Action::KeyBlank => "Insert blank key",
            Action::KeyCopy => "Insert duplicate key",
            Action::KeyInbetween => "Insert in-between",
            Action::Hold => "Hold (delete key)",
            Action::SizeDown => "Brush size down",
            Action::SizeUp => "Brush size up",
            Action::SizeSwap => "Brush size: swap to the one drawn at last",
            Action::StabilizerToggle => "Stabilizer on / off (this pen)",
            Action::SmoothingCycle => "Smoothing: next kind (this pen)",
            Action::Undo => "Undo",
            Action::Redo => "Redo",
            Action::ClearCell => "Clear current cell",
            Action::PasteImage => "Paste image as background",
            Action::ToggleCheckerBg => "Toggle checker backdrop (retired)",
            Action::TogglePanels => "Toggle floating panels",
            Action::ToggleMiniTimeline => "Toggle mini timeline",
            Action::ToggleLockAxes => "Shift lock: canvas / screen axes",
            Action::ZoomReset => "Reset zoom",
            Action::PanReset => "Reset pan",
            Action::RotateReset => "Reset rotation",
            Action::FlipHorizontal => "Flip view horizontally",
            Action::FlipVertical => "Flip view vertically",
            Action::SymmetryLeftRight => "Symmetry: mirror left ↔ right",
            Action::SymmetryTopBottom => "Symmetry: mirror top ↕ bottom",
            Action::SymmetryRadial => "Symmetry: radial copies",
            Action::SymmetryReset => "Symmetry: reset axis",
            Action::Symmetrize => "Symmetrize…",
            Action::ArtFlipH => "Flip art horizontally (selection / drawing)",
            Action::ArtFlipV => "Flip art vertically (selection / drawing)",
            Action::ArtRotateCw => "Rotate art 90° clockwise",
            Action::ArtRotateCcw => "Rotate art 90° anticlockwise",
            Action::ArtRotate180 => "Rotate art 180°",
            Action::CellCut => "Drawing: cut",
            Action::CellCopy => "Drawing: copy",
            Action::CellPaste => "Drawing: paste",
            Action::SelectionCut => "Selection: cut",
            Action::SelectionCopy => "Selection: copy",
            Action::SelectionPaste => "Selection: paste",
            Action::SelectionDelete => "Selection: delete",
            Action::SelectionDeselect => "Selection: deselect",
            Action::SelectAll => "Selection: select all",
            Action::SelectInvert => "Selection: invert",
            Action::SelectionFill => "Selection: fill with brush colour",
            Action::SelModeAdd => "Selection: add to (drag)",
            Action::SelModeSubtract => "Selection: remove from (drag)",
            Action::SelModeIntersect => "Selection: intersect with (drag)",
            Action::FillLassoErase => "Lasso fill: erase the shape instead (hold)",
            Action::FillLassoEnclose => "Lasso fill: switch Enclose & fill (hold)",
            Action::FillPolygonSnap => "Lasso fill: polygon edges in 15° steps (hold)",
            Action::ShapeMove => "Shape / box being dragged: move it (hold)",
            Action::ShapeCentre => "Shape / box being dragged: from the centre; a grid's vanishing point: both move (hold)",
            Action::TrackClear => "Timeline: delete drawings (leave a gap)",
            Action::TrackCloseGap => "Timeline: delete drawings (close gap)",
            Action::TrackReverse => "Timeline: reverse drawings",
            Action::TrackSwing => "Timeline: swing drawings (forward, then back)",
            Action::TrackOnes => "Timeline: put drawings on 1s",
            Action::TrackTwos => "Timeline: put drawings on 2s",
            Action::TrackThrees => "Timeline: put drawings on 3s",
            Action::ReplaceColor => "Replace color…",
            Action::TrackUnlink => "Timeline: make drawings independent",
            Action::SaveProject => "Save project",
            Action::SaveProjectAs => "Save project as…",
            Action::OpenProject => "Open project",
            Action::CopyFrame => "Copy frame to clipboard",
            Action::CanvasZoom => "Canvas: zoom (drag)",
            Action::CanvasPan => "Canvas: pan (drag)",
            Action::CanvasRotate => "Canvas: rotate (drag)",
            Action::HoldToolAdjust => "Canvas: adjust tool (drag)",
            Action::HoldScrub => "Canvas: scrub frames (drag)",
            Action::HoldFlip => "Canvas: flip drawings (drag)",
            Action::HoldSwatchPie => "Canvas: swatch pie (drag)",
            Action::LayerTransformToggle => "Layer transform mode",
            Action::TransformKeyAdd => "Add transform key",
            Action::TransformKeyDelete => "Delete transform key",
            Action::CameraEditToggle => "Camera edit mode",
            Action::CameraBoxToggle => "Draw camera box",
            Action::CameraKeyAdd => "Add camera key",
            Action::CameraKeyDelete => "Delete camera key",
            Action::CameraLookThrough => "Look through camera",
            Action::CameraKeyPrev => "Previous camera key",
            Action::CameraKeyNext => "Next camera key",
            Action::PieTools => "Pie: Tools",
            Action::PieTiming => "Pie: Timing",
            Action::PieLayers => "Pie: Layers",
            Action::PieSelection => "Pie: Selection",
            Action::PieTransform => "Pie: Transform art",
            Action::PieView => "Pie: View",
            Action::PieAids => "Pie: Drawing aids",
            Action::PiePicked => "Pie: Picked drawings",
            Action::PieToolOptions => "Pie: Tool options",
            Action::PieSizes => "Pie: Brush sizes",
            Action::PieCustom1 => "Pie: custom 1",
            Action::PieCustom2 => "Pie: custom 2",
            Action::PieCustom3 => "Pie: custom 3",
            Action::PieCustom4 => "Pie: custom 4",
            Action::PieCustom5 => "Pie: custom 5",
            Action::PieCustom6 => "Pie: custom 6",
            Action::PieCustom7 => "Pie: custom 7",
            Action::PieCustom8 => "Pie: custom 8",
            Action::PieCustom9 => "Pie: custom 9",
            Action::PieCustom10 => "Pie: custom 10",
            Action::PieCustom11 => "Pie: custom 11",
            Action::PieCustom12 => "Pie: custom 12",
            Action::PieCustom13 => "Pie: custom 13",
            Action::PieCustom14 => "Pie: custom 14",
            Action::PieCustom15 => "Pie: custom 15",
            Action::PieCustom16 => "Pie: custom 16",
            Action::ShapeLine => "Shape: line",
            Action::ShapeRect => "Shape: rectangle",
            Action::ShapeEllipse => "Shape: ellipse",
            Action::LassoFreehand => "Selection shape: lasso",
            Action::LassoRect => "Selection shape: rectangle",
            Action::LassoEllipse => "Selection shape: ellipse",
            Action::LassoWand => "Selection shape: magic select",
            Action::FillBucket => "Fill: bucket",
            Action::FillLasso => "Fill: lasso",
            Action::FillEncloseToggle => "Fill: toggle Enclose & fill",
            Action::LiquifyPush => "Liquify: push",
            Action::LiquifySmooth => "Liquify: smooth",
            Action::AliasedToggle => "Toggle Aliased (the tool in hand)",
            Action::SmoothingNone => "Smoothing: none",
            Action::SmoothingBasic => "Smoothing: basic",
            Action::SmoothingWeighted => "Smoothing: weighted",
            Action::SmoothingStabilizer => "Smoothing: stabilizer",
            Action::SelectionGrow => "Grow selection",
            Action::SelectionShrink => "Shrink selection",
            Action::SelectionFeather => "Feather selection",
            Action::LayerNewCleanup => "New cleanup layer above (keys linked)",
            Action::GuideOnePoint => "Add guide: 1-point perspective",
            Action::GuideTwoPoint => "Add guide: 2-point perspective",
            Action::GuideSquare => "Add guide: square grid",
            Action::GuideIsometric => "Add guide: isometric grid",
            Action::GuideRuler => "Add guide: ruler",
            Action::GuideParallel => "Add guide: parallel lines",
            Action::GuidePoint => "Add guide: vanishing point",
            Action::GuideEllipse => "Add guide: ellipse",
            Action::GuideVisibleToggle => "Active guide: show or hide",
            Action::GuideLockToggle => "Active guide: lock",
            Action::GuideMagnetToggle => "Active guide: snap strokes to it",
            Action::GuideHorizonToggle => "Active guide: horizon and vanishing points",
            Action::GuideExtendToggle => "Active guide: extend lines to vanishing points",
            Action::GuideFillCanvasToggle => "Active guide: fill canvas",
            Action::GuideInfiniteToggle => "Active guide: infinite floor",
            Action::GuideDiagonalsToggle => "Active guide: cell diagonals",
            Action::GuideCentreLinesToggle => "Active guide: centre lines (an ellipse's axes)",
            Action::GuideRingsToggle => "Active guide: rings (ellipse)",
            Action::GuideInfiniteRulerToggle => "Active guide: infinite ruler",
            Action::GuideKeyAdd => "Active guide: key it on this frame",
            Action::GuideKeyDelete => "Active guide: delete its key on this frame",
            Action::GuideResetShape => "Active guide: reset shape",
            Action::GuideDuplicate => "Duplicate the active guide",
            Action::GuideRemove => "Remove the active guide",
            Action::OnionByKeysToggle => "Onion: count key drawings, not frames",
            Action::OnionMoreBefore => "Onion: one more ghost before",
            Action::OnionFewerBefore => "Onion: one fewer ghost before",
            Action::OnionMoreAfter => "Onion: one more ghost after",
            Action::OnionFewerAfter => "Onion: one fewer ghost after",
            Action::LoopToggle => "Loop playback",
            Action::StepOnes => "Step: on 1s",
            Action::StepTwos => "Step: on 2s",
            Action::StepThrees => "Step: on 3s",
            Action::AutoKeyDrawToggle => "Auto-key on drawing",
            Action::AutoKeyTransformToggle => "Auto-key on transform",
            Action::LayerLockToggle => "Lock the active layer",
            Action::LayerReferenceToggle => "Light-table reference layer, on or off",
            Action::LayerBlendNext => "Blend mode: the next one",
            Action::LayerBlendNormal => "Blend mode: Normal",
            Action::LayerBlendMultiply => "Blend mode: Multiply",
            Action::LayerOpacityUp => "Layer opacity up 10%",
            Action::LayerOpacityDown => "Layer opacity down 10%",
            Action::CameraGuideToggle => "Show the camera guide",
            Action::DimOutsideCameraToggle => "Dim outside the camera",
            Action::LayerBoundsToggle => "Show layer bounds",
            Action::LockBrushToViewToggle => "Lock brush size to the view",
            Action::TintOutsideToggle => "Tint outside the selection",
            Action::GoToFirstFrame => "Go to the first frame",
            Action::GoToLastFrame => "Go to the last frame",
            Action::GoToLoopStart => "Go to the loop start",
            Action::LoopStartHere => "Loop: start on this frame",
            Action::LoopEndHere => "Loop: end on this frame",
            Action::LoopPicked => "Loop: picked drawings, or the whole timeline again",
            Action::LoopWhole => "Loop: the whole timeline",
            Action::LayerDuplicate => "Duplicate layer",
            Action::LayerMergeDown => "Merge layer down",
            Action::OnionPinFrame => "Onion: pin this frame, or unpin it",
            Action::FillAllVisibleToggle => "Fill: read all visible layers",
            Action::FillBehindToggle => "Fill: behind existing paint",
            Action::FillBoilToggle => "Fill: grain boils per drawing",
            Action::BlenderPerspective => "Blender: get perspective from camera",
            Action::BlenderFrameToBackground => "Blender: camera view to background",
            Action::BlenderFramesToBackground => "Blender: camera frames to background",
            Action::BlenderGrabAgain => "Blender: grab again, as last time",
            Action::BlenderSendPerspective => "Blender: send perspective to Blender",
        }
    }

    /// The name a pie's wedge shows: short, to fit. The full
    /// [`Action::label`] for anything without one of its own.
    pub fn short_label(self) -> &'static str {
        match self {
            Action::ToolPencil => "Pen 1",
            Action::ToolInk => "Pen 2",
            Action::ToolPen3 => "Pen 3",
            Action::ToolPen4 => "Pen 4",
            Action::ToolPen5 => "Pen 5",
            Action::ToolPen6 => "Pen 6",
            Action::PenNext => "Next pen",
            Action::PenPrev => "Prev. pen",
            Action::PenSwap => "Last pen",
            Action::ToolEraser => "Eraser",
            Action::ToolFill => "Fill",
            Action::PickScreenColor => "Pick colour",
            Action::ToolShape => "Shape",
            Action::ToolTracker => "Tracker",
            Action::ToolLasso => "Lasso",
            Action::ToolPerspective => "Guides",
            Action::ToolLiquify => "Liquify",
            Action::TogglePerspectiveGrid => "Guides on",
            Action::TogglePerspectiveSnap => "Snap to guide",
            Action::PerspectiveNextGrid => "Next guide",
            Action::PlayPause => "Play",
            Action::PlayPauseHere => "Play here",
            Action::FramePrev => "Prev. frame",
            Action::FrameNext => "Next frame",
            Action::KeyJumpPrev => "Prev. key",
            Action::KeyJumpNext => "Next key",
            Action::FrameAdd => "Add frame",
            Action::FrameDuplicate => "Duplicate",
            Action::FrameDelete => "Delete frame",
            Action::FrameInsertBefore => "Insert before",
            Action::OnionToggle => "Onion",
            Action::LayerAdd => "New layer",
            Action::LayerDelete => "Delete layer",
            Action::LayerGroup => "Group",
            Action::LayerUngroup => "Ungroup",
            Action::LayerToggleVisible => "Visible",
            Action::LayerLast => "Last layer",
            Action::LayerSelectAbove => "Layer above",
            Action::LayerSelectBelow => "Layer below",
            Action::LayerMoveUp => "Move up",
            Action::LayerMoveDown => "Move down",
            Action::PickLayer => "Pick layer",
            Action::FadeOthersToggle => "Fade others",
            Action::WheelPinToggle => "Pin wheel",
            Action::LayerClipToggle => "Clip",
            Action::LayerAlphaLockToggle => "Alpha lock",
            Action::LayerRename => "Rename",
            Action::LayerKeyLinkBelow => "Link keys",
            Action::KeyBlank => "Blank key",
            Action::KeyCopy => "Copy key",
            Action::KeyInbetween => "In-between",
            Action::Hold => "Hold",
            Action::SizeDown => "Smaller",
            Action::SizeUp => "Bigger",
            Action::SizeSwap => "Size swap",
            Action::StabilizerToggle => "Stabilizer",
            Action::SmoothingCycle => "Next smoothing",
            Action::Undo => "Undo",
            Action::Redo => "Redo",
            Action::ClearCell => "Clear",
            Action::PasteImage => "Paste image",
            Action::TogglePanels => "Panels",
            Action::ToggleMiniTimeline => "Mini timeline",
            Action::ToggleLockAxes => "Lock axes",
            Action::ZoomReset => "Fit zoom",
            Action::PanReset => "Centre view",
            Action::RotateReset => "Straighten",
            Action::FlipHorizontal => "Flip view",
            Action::FlipVertical => "Flip view V",
            Action::SymmetryLeftRight => "Mirror L|R",
            Action::SymmetryTopBottom => "Mirror T|B",
            Action::SymmetryRadial => "Radial",
            Action::SymmetryReset => "Axis reset",
            Action::Symmetrize => "Symmetrize",
            Action::ArtFlipH => "Flip H",
            Action::ArtFlipV => "Flip V",
            Action::ArtRotateCw => "Rotate CW",
            Action::ArtRotateCcw => "Rotate CCW",
            Action::ArtRotate180 => "Rotate 180",
            Action::CellCut => "Cut drawing",
            Action::CellCopy => "Copy drawing",
            Action::CellPaste => "Paste drawing",
            Action::SelectionCut => "Cut",
            Action::SelectionCopy => "Copy",
            Action::SelectionPaste => "Paste",
            Action::SelectionDelete => "Clear inside",
            Action::SelectionDeselect => "Deselect",
            Action::SelectAll => "Select all",
            Action::SelectInvert => "Invert",
            Action::SelectionFill => "Fill selection",
            Action::TrackClear => "Clear",
            Action::TrackCloseGap => "Close gap",
            Action::TrackReverse => "Reverse",
            Action::TrackSwing => "Swing",
            Action::TrackOnes => "On 1s",
            Action::TrackTwos => "On 2s",
            Action::TrackThrees => "On 3s",
            Action::ReplaceColor => "Replace colour",
            Action::TrackUnlink => "Make own",
            Action::SaveProject => "Save",
            Action::SaveProjectAs => "Save as",
            Action::OpenProject => "Open",
            Action::CopyFrame => "Copy frame",
            Action::LayerTransformToggle => "Transform",
            Action::TransformKeyAdd => "Key pose",
            Action::TransformKeyDelete => "Delete pose",
            Action::CameraEditToggle => "Camera edit",
            Action::CameraBoxToggle => "Camera box",
            Action::CameraKeyAdd => "Camera key",
            Action::CameraKeyDelete => "Del. cam key",
            Action::CameraLookThrough => "Look through",
            Action::CameraKeyPrev => "Prev. cam key",
            Action::CameraKeyNext => "Next cam key",
            Action::ShapeLine => "Line",
            Action::ShapeRect => "Rectangle",
            Action::ShapeEllipse => "Ellipse",
            Action::LassoFreehand => "Lasso",
            Action::LassoRect => "Rectangle",
            Action::LassoEllipse => "Ellipse",
            Action::LassoWand => "Magic select",
            Action::FillBucket => "Bucket",
            Action::FillLasso => "Lasso fill",
            Action::FillEncloseToggle => "Enclose",
            Action::LiquifyPush => "Push",
            Action::LiquifySmooth => "Smooth",
            Action::AliasedToggle => "Aliased",
            Action::SmoothingNone => "No smoothing",
            Action::SmoothingBasic => "Basic",
            Action::SmoothingWeighted => "Weighted",
            Action::SmoothingStabilizer => "Stabilizer",
            Action::SelectionGrow => "Grow",
            Action::SelectionShrink => "Shrink",
            Action::SelectionFeather => "Feather",
            Action::LayerNewCleanup => "Cleanup layer",
            Action::GuideOnePoint => "1-point",
            Action::GuideTwoPoint => "2-point",
            Action::GuideSquare => "Square grid",
            Action::GuideIsometric => "Isometric",
            Action::GuideRuler => "Ruler",
            Action::GuideParallel => "Parallel",
            Action::GuidePoint => "Vanish point",
            Action::GuideEllipse => "Ellipse guide",
            Action::GuideVisibleToggle => "Show guide",
            Action::GuideLockToggle => "Lock guide",
            Action::GuideMagnetToggle => "Guide magnet",
            Action::GuideHorizonToggle => "Horizon",
            Action::GuideExtendToggle => "Extend lines",
            Action::GuideFillCanvasToggle => "Fill canvas",
            Action::GuideInfiniteToggle => "Infinite floor",
            Action::GuideDiagonalsToggle => "Diagonals",
            Action::GuideCentreLinesToggle => "Centre lines",
            Action::GuideRingsToggle => "Rings",
            Action::GuideInfiniteRulerToggle => "Infinite ruler",
            Action::GuideKeyAdd => "Key guide",
            Action::GuideKeyDelete => "Del. guide key",
            Action::GuideResetShape => "Reset guide",
            Action::GuideDuplicate => "Copy guide",
            Action::GuideRemove => "Remove guide",
            Action::OnionByKeysToggle => "Onion by keys",
            Action::OnionMoreBefore => "Onion + before",
            Action::OnionFewerBefore => "Onion − before",
            Action::OnionMoreAfter => "Onion + after",
            Action::OnionFewerAfter => "Onion − after",
            Action::LoopToggle => "Loop",
            Action::StepOnes => "On 1s",
            Action::StepTwos => "On 2s",
            Action::StepThrees => "On 3s",
            Action::AutoKeyDrawToggle => "Auto-key draw",
            Action::AutoKeyTransformToggle => "Auto-key move",
            Action::LayerLockToggle => "Lock layer",
            Action::LayerReferenceToggle => "Reference",
            Action::LayerBlendNext => "Next blend",
            Action::LayerBlendNormal => "Normal",
            Action::LayerBlendMultiply => "Multiply",
            Action::LayerOpacityUp => "Opacity +",
            Action::LayerOpacityDown => "Opacity −",
            Action::CameraGuideToggle => "Camera guide",
            Action::DimOutsideCameraToggle => "Dim outside",
            Action::LayerBoundsToggle => "Layer bounds",
            Action::LockBrushToViewToggle => "Brush to view",
            Action::TintOutsideToggle => "Tint outside",
            Action::GoToFirstFrame => "First frame",
            Action::GoToLastFrame => "Last frame",
            Action::GoToLoopStart => "Loop start",
            Action::LoopStartHere => "Loop from",
            Action::LoopEndHere => "Loop to",
            Action::LoopPicked => "Loop picked",
            Action::LoopWhole => "Loop all",
            Action::LayerDuplicate => "Duplicate layer",
            Action::LayerMergeDown => "Merge down",
            Action::OnionPinFrame => "Pin frame",
            Action::FillAllVisibleToggle => "All visible",
            Action::FillBehindToggle => "Behind",
            Action::FillBoilToggle => "Boil",
            Action::BlenderPerspective => "Blender grid",
            Action::BlenderFrameToBackground => "Blender frame",
            Action::BlenderFramesToBackground => "Blender frames",
            Action::BlenderGrabAgain => "Grab again",
            Action::BlenderSendPerspective => "Send view",
            _ => self.label(),
        }
    }

    /// The actions that pick each pen slot, slot 1 first.
    pub const PENS: [Action; 6] = [
        Action::ToolPencil,
        Action::ToolInk,
        Action::ToolPen3,
        Action::ToolPen4,
        Action::ToolPen5,
        Action::ToolPen6,
    ];

    /// The pen slot this action picks, from 0, if it picks one.
    pub fn pen_slot(self) -> Option<usize> {
        Self::PENS.iter().position(|&a| a == self)
    }

    /// `Some(n)` for the "select layer n" actions: n counts rows down from
    /// the top of the Layers panel, starting at 1.
    pub fn layer_pick(self) -> Option<usize> {
        Some(match self {
            Action::LayerPick1 => 1,
            Action::LayerPick2 => 2,
            Action::LayerPick3 => 3,
            Action::LayerPick4 => 4,
            Action::LayerPick5 => 5,
            Action::LayerPick6 => 6,
            Action::LayerPick7 => 7,
            Action::LayerPick8 => 8,
            Action::LayerPick9 => 9,
            _ => return None,
        })
    }

    /// The heading it is listed under in Settings ▸ Keys. Every action
    /// names one, so a new action can't be left out of the list.
    pub fn group(self) -> KeyGroup {
        use Action as A;
        use KeyGroup as G;
        match self {
            A::ToolPencil
            | A::ToolInk
            | A::ToolPen3
            | A::ToolPen4
            | A::ToolPen5
            | A::ToolPen6
            | A::PenNext
            | A::PenPrev
            | A::PenSwap
            | A::ToolEraser
            | A::ToolFill
            | A::ToolColorPicker
            | A::PickScreenColor
            | A::ToolShape
            | A::ToolTracker
            | A::ToolLasso
            | A::ToolPerspective
            | A::ToolLiquify => G::Tools,
            A::SizeDown
            | A::SizeUp
            | A::SizeSwap
            | A::StabilizerToggle
            | A::SmoothingCycle
            | A::WheelPinToggle
            | A::ReplaceColor => G::Brush,
            A::PlayPause
            | A::PlayPauseHere
            | A::FramePrev
            | A::FrameNext
            | A::KeyJumpPrev
            | A::KeyJumpNext
            | A::FrameAdd
            | A::FrameDuplicate
            | A::FrameDelete
            | A::FrameInsertBefore
            | A::OnionToggle
            | A::KeyBlank
            | A::KeyCopy
            | A::KeyInbetween
            | A::Hold
            | A::ClearCell
            | A::CellCut
            | A::CellCopy
            | A::CellPaste
            | A::TrackClear
            | A::TrackCloseGap
            | A::TrackReverse
            | A::TrackSwing
            | A::TrackOnes
            | A::TrackTwos
            | A::TrackThrees
            | A::TrackUnlink => G::Frames,
            A::LayerAdd
            | A::LayerDelete
            | A::LayerGroup
            | A::LayerUngroup
            | A::LayerToggleVisible
            | A::LayerLast
            | A::LayerSelectAbove
            | A::LayerSelectBelow
            | A::LayerSelectTop
            | A::LayerSelectBottom
            | A::LayerMoveUp
            | A::LayerMoveDown
            | A::LayerPick1
            | A::LayerPick2
            | A::LayerPick3
            | A::LayerPick4
            | A::LayerPick5
            | A::LayerPick6
            | A::LayerPick7
            | A::LayerPick8
            | A::LayerPick9
            | A::PickLayer
            | A::FadeOthersToggle
            | A::LayerClipToggle
            | A::LayerAlphaLockToggle
            | A::LayerRename
            | A::LayerKeyLinkBelow => G::Layers,
            A::SelectionCut
            | A::SelectionCopy
            | A::SelectionPaste
            | A::SelectionDelete
            | A::SelectionDeselect
            | A::SelectAll
            | A::SelectInvert
            | A::SelectionFill => G::Selection,
            A::ArtFlipH
            | A::ArtFlipV
            | A::ArtRotateCw
            | A::ArtRotateCcw
            | A::ArtRotate180
            | A::LayerTransformToggle
            | A::TransformKeyAdd
            | A::TransformKeyDelete => G::Transform,
            A::ToggleCheckerBg
            | A::TogglePanels
            | A::ToggleMiniTimeline
            | A::ToggleLockAxes
            | A::ZoomReset
            | A::PanReset
            | A::RotateReset
            | A::FlipHorizontal
            | A::FlipVertical => G::View,
            A::TogglePerspectiveGrid
            | A::TogglePerspectiveSnap
            | A::PerspectiveNextGrid
            | A::SymmetryLeftRight
            | A::SymmetryTopBottom
            | A::SymmetryRadial
            | A::SymmetryReset
            | A::Symmetrize => G::Aids,
            A::CameraEditToggle
            | A::CameraBoxToggle
            | A::CameraKeyAdd
            | A::CameraKeyDelete
            | A::CameraLookThrough
            | A::CameraKeyPrev
            | A::CameraKeyNext => G::Camera,
            A::Undo
            | A::Redo
            | A::PasteImage
            | A::SaveProject
            | A::SaveProjectAs
            | A::OpenProject
            | A::CopyFrame => G::File,
            A::PieTools
            | A::PieTiming
            | A::PieLayers
            | A::PieSelection
            | A::PieTransform
            | A::PieView
            | A::PieAids
            | A::PiePicked
            | A::PieToolOptions
            | A::PieSizes
            | A::PieCustom1
            | A::PieCustom2
            | A::PieCustom3
            | A::PieCustom4
            | A::PieCustom5
            | A::PieCustom6
            | A::PieCustom7
            | A::PieCustom8
            | A::PieCustom9
            | A::PieCustom10
            | A::PieCustom11
            | A::PieCustom12
            | A::PieCustom13
            | A::PieCustom14
            | A::PieCustom15
            | A::PieCustom16 => G::Pies,
            A::ShapeLine
            | A::ShapeRect
            | A::ShapeEllipse
            | A::LassoFreehand
            | A::LassoRect
            | A::LassoEllipse
            | A::LassoWand
            | A::FillBucket
            | A::FillLasso
            | A::FillEncloseToggle
            | A::LiquifyPush
            | A::LiquifySmooth => G::Tools,
            A::AliasedToggle
            | A::SmoothingNone
            | A::SmoothingBasic
            | A::SmoothingWeighted
            | A::SmoothingStabilizer => G::Brush,
            A::SelectionGrow
            | A::SelectionShrink
            | A::SelectionFeather => G::Selection,
            A::LayerNewCleanup => G::Layers,
            A::GuideOnePoint
            | A::GuideTwoPoint
            | A::GuideSquare
            | A::GuideIsometric
            | A::GuideRuler
            | A::GuideParallel
            | A::GuidePoint
            | A::GuideEllipse => G::Aids,
            A::GuideVisibleToggle
            | A::GuideLockToggle
            | A::GuideMagnetToggle
            | A::GuideHorizonToggle
            | A::GuideExtendToggle
            | A::GuideFillCanvasToggle
            | A::GuideInfiniteToggle
            | A::GuideDiagonalsToggle
            | A::GuideCentreLinesToggle
            | A::GuideRingsToggle
            | A::GuideInfiniteRulerToggle
            | A::GuideKeyAdd
            | A::GuideKeyDelete
            | A::GuideResetShape
            | A::GuideDuplicate
            | A::GuideRemove => G::Aids,
            A::OnionByKeysToggle
            | A::OnionMoreBefore
            | A::OnionFewerBefore
            | A::OnionMoreAfter
            | A::OnionFewerAfter
            | A::LoopToggle
            | A::StepOnes
            | A::StepTwos
            | A::StepThrees
            | A::AutoKeyDrawToggle
            | A::AutoKeyTransformToggle => G::Frames,
            A::LayerLockToggle
            | A::LayerReferenceToggle
            | A::LayerBlendNext
            | A::LayerBlendNormal
            | A::LayerBlendMultiply
            | A::LayerOpacityUp
            | A::LayerOpacityDown => G::Layers,
            A::CameraGuideToggle
            | A::DimOutsideCameraToggle => G::Camera,
            A::LayerBoundsToggle
            | A::LockBrushToViewToggle
            | A::TintOutsideToggle => G::View,
            A::GoToFirstFrame | A::GoToLastFrame | A::GoToLoopStart | A::OnionPinFrame => G::Frames,
            A::LoopStartHere | A::LoopEndHere | A::LoopPicked | A::LoopWhole => G::Frames,
            A::LayerDuplicate | A::LayerMergeDown => G::Layers,
            A::FillAllVisibleToggle | A::FillBehindToggle | A::FillBoilToggle => G::Tools,
            A::BlenderPerspective
            | A::BlenderFrameToBackground
            | A::BlenderFramesToBackground
            | A::BlenderGrabAgain
            | A::BlenderSendPerspective => G::File,
            A::SelModeAdd
            | A::SelModeSubtract
            | A::SelModeIntersect
            | A::FillLassoErase
            | A::FillLassoEnclose
            | A::FillPolygonSnap
            | A::ShapeMove
            | A::ShapeCentre
            | A::CanvasZoom
            | A::CanvasPan
            | A::CanvasRotate
            | A::HoldToolAdjust
            | A::HoldScrub
            | A::HoldFlip
            | A::HoldSwatchPie => G::Held,
        }
    }

    /// Picks a tool outright: held down while the tool is used, letting go
    /// brings back the tool before (see `app::spring`).
    pub fn is_tool_key(self) -> bool {
        self.pen_slot().is_some()
            || matches!(
                self,
                Action::ToolEraser
                    | Action::ToolFill
                    | Action::ToolShape
                    | Action::ToolTracker
                    | Action::ToolLasso
                    | Action::ToolPerspective
                    | Action::ToolLiquify
            )
    }

    /// Fires on the key's first key-down only, never on the auto-repeat that
    /// holding it sends: a tool key is held on purpose, and its repeats would
    /// swap the Fill tool's bucket and lasso, or arm and disarm the pick.
    pub fn fires_once(self) -> bool {
        self.is_tool_key() || self == Action::PickLayer || crate::input::pie::PieId::of_action(self).is_some()
    }

    /// Held while a canvas drag starts, rather than pressed: the drag
    /// gestures and the selection modes. Its combo can be a key, bare
    /// modifiers or both, and it never fires as a press.
    pub fn is_hold(self) -> bool {
        self.hold_drag().is_some()
            || matches!(
                self,
                Action::SelModeAdd
                    | Action::SelModeSubtract
                    | Action::SelModeIntersect
                    | Action::FillLassoErase
                    | Action::FillLassoEnclose
                    | Action::FillPolygonSnap
                    | Action::ShapeMove
                    | Action::ShapeCentre
            )
    }

    /// Read only once a drag is under way, never at its press: the press
    /// holds on the same keys keep their meaning there.
    pub fn is_mid_drag(self) -> bool {
        matches!(self, Action::ShapeMove | Action::ShapeCentre)
    }

    /// The drag a hold action starts. `None` for everything else, the
    /// selection modes included — those change what a Lasso drag does
    /// instead of replacing it.
    pub fn hold_drag(self) -> Option<ButtonDrag> {
        Some(match self {
            Action::CanvasZoom => ButtonDrag::Zoom,
            Action::CanvasPan => ButtonDrag::Pan,
            Action::CanvasRotate => ButtonDrag::Rotate,
            Action::HoldToolAdjust => ButtonDrag::ToolAdjust,
            Action::HoldScrub => ButtonDrag::Scrub,
            Action::HoldFlip => ButtonDrag::Flip,
            Action::HoldSwatchPie => ButtonDrag::SwatchPie,
            _ => return None,
        })
    }
}

/// The headings Settings ▸ Keys lists the bindings under, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyGroup {
    Tools,
    Brush,
    Frames,
    Layers,
    Selection,
    Transform,
    View,
    Aids,
    Camera,
    File,
    /// The keys that open the pie menus.
    Pies,
    /// Held while a canvas drag starts rather than pressed — the
    /// [`Action::is_hold`] ones, listed last with their own note.
    Held,
}

impl KeyGroup {
    pub const ALL: [KeyGroup; 12] = [
        KeyGroup::Tools,
        KeyGroup::Brush,
        KeyGroup::Frames,
        KeyGroup::Layers,
        KeyGroup::Selection,
        KeyGroup::Transform,
        KeyGroup::View,
        KeyGroup::Aids,
        KeyGroup::Camera,
        KeyGroup::File,
        KeyGroup::Pies,
        KeyGroup::Held,
    ];

    pub fn label(self) -> &'static str {
        match self {
            KeyGroup::Tools => "Tools",
            KeyGroup::Brush => "Brush and colour",
            KeyGroup::Frames => "Frames and timing",
            KeyGroup::Layers => "Layers",
            KeyGroup::Selection => "Selection",
            KeyGroup::Transform => "Transform",
            KeyGroup::View => "View",
            KeyGroup::Aids => "Drawing aids",
            KeyGroup::Camera => "Camera",
            KeyGroup::File => "Edit and file",
            KeyGroup::Pies => "Pie menus",
            KeyGroup::Held => "Held while dragging",
        }
    }
}

/// Whether Settings ▸ Keys' search box shows `action`, shown as `label`
/// and bound to `combo`: `query` is in that name, its group's name or its
/// combo as shown, case and spaces ignored. An empty query shows everything.
pub fn search_matches(action: Action, label: &str, combo: Option<KeyCombo>, query: &str) -> bool {
    let squash = |s: &str| -> String {
        s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
    };
    let q = squash(query);
    if q.is_empty() {
        return true;
    }
    squash(label).contains(&q)
        || squash(action.group().label()).contains(&q)
        || combo.is_some_and(|c| squash(&c.display()).contains(&q))
}

/// The drag gestures in the order they win when several are held at once
/// with equally specific combos.
pub const HOLD_DRAGS: [Action; 7] = [
    Action::CanvasZoom,
    Action::CanvasRotate,
    Action::CanvasPan,
    Action::HoldToolAdjust,
    Action::HoldScrub,
    Action::HoldFlip,
    Action::HoldSwatchPie,
];

#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub struct KeyCombo {
    /// `None` = modifier-only combo (canvas nav gestures held during a drag).
    pub key: Option<egui::Key>,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl KeyCombo {
    pub fn plain(key: egui::Key) -> Self {
        Self {
            key: Some(key),
            ctrl: false,
            shift: false,
            alt: false,
        }
    }
    pub fn ctrl(key: egui::Key) -> Self {
        Self {
            key: Some(key),
            ctrl: true,
            shift: false,
            alt: false,
        }
    }
    pub fn shift(key: egui::Key) -> Self {
        Self {
            key: Some(key),
            ctrl: false,
            shift: true,
            alt: false,
        }
    }
    pub fn alt(key: egui::Key) -> Self {
        Self {
            key: Some(key),
            ctrl: false,
            shift: false,
            alt: true,
        }
    }

    pub fn ctrl_shift(key: egui::Key) -> Self {
        Self {
            key: Some(key),
            ctrl: true,
            shift: true,
            alt: false,
        }
    }

    pub fn ctrl_alt(key: egui::Key) -> Self {
        Self {
            key: Some(key),
            ctrl: true,
            shift: false,
            alt: true,
        }
    }

    pub fn shift_alt(key: egui::Key) -> Self {
        Self {
            key: Some(key),
            ctrl: false,
            shift: true,
            alt: true,
        }
    }

    /// A combo with no key — only modifiers. Used for canvas drag gestures.
    pub fn modifier_only(ctrl: bool, shift: bool, alt: bool) -> Self {
        Self {
            key: None,
            ctrl,
            shift,
            alt,
        }
    }

    pub fn display(self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        if self.alt {
            s.push_str("Alt+");
        }
        match self.key {
            Some(k) => s.push_str(k.name()),
            None => {
                // Modifier-only: drop the trailing '+'.
                if s.ends_with('+') {
                    s.pop();
                }
            }
        }
        s
    }

    /// Matches if the given egui input state had this combo pressed this
    /// frame (with matching modifier state, ignoring caps/super). Modifier-only
    /// combos never match here — they are drag gestures, see `held`.
    pub fn matches(self, i: &egui::InputState) -> bool {
        let Some(key) = self.key else {
            return false;
        };
        let m = i.modifiers;
        if m.ctrl != self.ctrl || m.shift != self.shift || m.alt != self.alt {
            return false;
        }
        i.key_pressed(key)
    }

    /// True while this combo is held: its key down (if it has one) with
    /// exactly its modifiers. A combo with no key needs at least one modifier.
    /// Used to pick a drag gesture as the drag starts.
    pub fn held(self, i: &egui::InputState) -> bool {
        let m = i.modifiers;
        let mods = m.ctrl == self.ctrl && m.shift == self.shift && m.alt == self.alt;
        match self.key {
            Some(k) => mods && i.key_down(k),
            None => mods && (self.ctrl || self.shift || self.alt),
        }
    }

    /// True while every part of this combo is still down. Looser than
    /// [`KeyCombo::held`]: a modifier pressed on top doesn't count as letting
    /// go, so a gesture started on Space survives Shift going down mid-drag.
    pub fn still_held(self, i: &egui::InputState) -> bool {
        let m = i.modifiers;
        self.key.map_or(true, |k| i.key_down(k))
            && (!self.ctrl || m.ctrl)
            && (!self.shift || m.shift)
            && (!self.alt || m.alt)
    }
}

/// Capture for a hold binding in Settings, which — unlike a press binding —
/// may be bare modifiers. egui reports no key for Shift, Ctrl or Alt on their
/// own, so a bare-modifier combo is the set of modifiers held at their peak,
/// taken when the last of them comes back up.
#[derive(Clone, Copy, Debug, Default)]
pub struct HoldCapture {
    /// Everything held when capture began has been let go. Until then,
    /// modifiers still down from whatever started the capture are ignored.
    armed: bool,
    peak: (bool, bool, bool),
}

impl HoldCapture {
    /// One frame of capture: the modifiers held now, and the key pressed this
    /// frame if any. Returns the captured combo once there is one.
    pub fn step(&mut self, mods: egui::Modifiers, pressed: Option<egui::Key>) -> Option<KeyCombo> {
        if let Some(key) = pressed {
            *self = Self::default();
            return Some(KeyCombo {
                key: Some(key),
                ctrl: mods.ctrl,
                shift: mods.shift,
                alt: mods.alt,
            });
        }
        let now = (mods.ctrl, mods.shift, mods.alt);
        let any = now.0 || now.1 || now.2;
        if !self.armed {
            self.armed = !any;
            return None;
        }
        if any {
            self.peak = (self.peak.0 || now.0, self.peak.1 || now.1, self.peak.2 || now.2);
            return None;
        }
        let (c, s, a) = std::mem::take(&mut self.peak);
        (c || s || a).then(|| KeyCombo::modifier_only(c, s, a))
    }
}

// --- (de)serialise as a single string like "Ctrl+Shift+Z" or "B" ---

impl Serialize for KeyCombo {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_str(&self.display())
    }
}

impl<'de> Deserialize<'de> for KeyCombo {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let s: String = Deserialize::deserialize(de)?;
        parse_combo(&s).ok_or_else(|| serde::de::Error::custom(format!("bad key combo: {s}")))
    }
}

fn parse_combo(s: &str) -> Option<KeyCombo> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut key_name: Option<&str> = None;
    for part in s.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" | "super" | "meta" => ctrl = true,
            "shift" => shift = true,
            "alt" | "option" => alt = true,
            _ => key_name = Some(part),
        }
    }
    // `Ctrl++` splits into an empty last part: the key is `+` itself.
    if key_name == Some("") && s.trim_end().ends_with("++") {
        key_name = Some("+");
    }
    let key = match key_name {
        // Any case: `space`, `delete` and `esc` are how people write them.
        Some(name) => Some(
            egui::Key::from_name(name)
                // egui's short forms (`Esc`, `Del`) are capitalised.
                .or_else(|| {
                    let mut c = name.chars();
                    let first = c.next()?.to_ascii_uppercase();
                    egui::Key::from_name(&format!("{first}{}", c.as_str().to_ascii_lowercase()))
                })
                .or_else(|| egui::Key::ALL.iter().copied().find(|k| k.name().eq_ignore_ascii_case(name)))?,
        ),
        None => {
            // Modifier-only combo is valid only if at least one modifier is set.
            if !(ctrl || shift || alt) {
                return None;
            }
            None
        }
    };
    Some(KeyCombo {
        key,
        ctrl,
        shift,
        alt,
    })
}

// --- clashes, as the Settings list flags them ---

/// Something else on a binding's combo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    /// Another action on the same combo. On a press both fire; held for a
    /// drag, only one of them can ever start it.
    Action(Action),
    /// A key the app reads outside this map; the text says what it does.
    Builtin(&'static str),
    /// Another action on the same combo by design, kept apart by the rule in
    /// the text. Shown as a note, not a conflict.
    Shared(Action, &'static str),
}

impl Clash {
    /// A real problem, as opposed to a note.
    pub fn is_conflict(self) -> bool {
        !matches!(self, Clash::Shared(..))
    }
}

/// Why `a` and `b` may share a combo, when they may. The dispatch loop in
/// `AppState::handle_keys` lets exactly one of these through.
fn shared_on_purpose(a: Action, b: Action) -> Option<&'static str> {
    match (a.min(b), a.max(b)) {
        (Action::SelectionDelete, Action::TrackClear) => Some(
            "drawings selected in the timeline take the press; otherwise the selection does",
        ),
        (Action::SelModeAdd, Action::FillLassoEnclose)
        | (Action::SelModeSubtract, Action::FillLassoErase)
        | (Action::SelModeIntersect, Action::FillPolygonSnap) => {
            Some("the Lasso tool reads one, the Fill tool's lasso the other")
        }
        (a, b) if a.is_mid_drag() != b.is_mid_drag() => Some(
            "pressed partway through a shape or box drag it moves or centres that; \
             anywhere else the other has it",
        ),
        _ => None,
    }
}

/// What a combo collides with among the keys `AppState::handle_keys` and
/// [`ShortcutMap::poll_actions`] read directly. Those read the key whatever
/// the modifiers, except the Redo alias, which wants Ctrl and Shift.
///
/// Tab and ` are not here: what gets through a focused widget on them is
/// whatever the map binds there ([`FOCUS_PASS_KEYS`]), so binding them is no
/// different from binding any other key.
fn builtin_clash(action: Action, c: KeyCombo) -> Option<&'static str> {
    use egui::Key as K;
    if action.is_mid_drag() && c.key.is_none() && c.shift {
        return Some("Shift partway through a drag also squares it up");
    }
    match c.key? {
        K::Z if c.ctrl && c.shift && action != Action::Redo => {
            Some("Ctrl+Shift+Z always redoes as well")
        }
        K::ArrowUp | K::ArrowDown | K::ArrowLeft | K::ArrowRight => {
            Some("The arrow keys also nudge the selection while there is one")
        }
        _ => None,
    }
}

/// Whether this frame has a key-down for `combo`'s key that isn't an
/// auto-repeat.
fn fresh_press(i: &egui::InputState, combo: &KeyCombo) -> bool {
    i.events.iter().any(|e| {
        matches!(e, egui::Event::Key { key, pressed: true, repeat: false, .. } if Some(*key) == combo.key)
    })
}

/// Keys that still reach the map while a widget has keyboard focus. Tab
/// would otherwise only walk focus from field to field, which is how panels
/// hidden and shown again could leave every shortcut dead; ` is a character
/// no name or number field needs. Whatever the map binds to them fires,
/// matched exactly like any other press.
pub const FOCUS_PASS_KEYS: [egui::Key; 2] = [egui::Key::Tab, egui::Key::Backtick];

/// Every key Settings will take as a binding.
pub const CAPTURE_KEYS: [egui::Key; 65] = {
    use egui::Key::*;
    [
        A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z, Num0, Num1,
        Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9, OpenBracket, CloseBracket, Semicolon, Comma,
        Period, Slash, Backslash, Minus, Equals, Space, Tab, Backspace, Backtick, F1, F2, F3, F4,
        F5, F6, F7, F8, F9, F10, F11, F12, ArrowUp, ArrowDown, ArrowLeft, ArrowRight,
    ]
};

// --- the mouse wheel ---

/// The modifier the wheel is turned with. Each holds one [`WheelAction`], so
/// the wheel can't clash with itself; two modifiers or more do nothing.
#[derive(Clone, Copy, Eq, PartialEq, Hash, Ord, PartialOrd, Debug)]
pub enum WheelSlot {
    Plain,
    Shift,
    Ctrl,
    Alt,
}

impl WheelSlot {
    pub const ALL: [WheelSlot; 4] = [WheelSlot::Plain, WheelSlot::Shift, WheelSlot::Ctrl, WheelSlot::Alt];

    /// The line it goes by in `shortcuts.toml`.
    pub fn key(self) -> &'static str {
        match self {
            WheelSlot::Plain => "wheel",
            WheelSlot::Shift => "shift_wheel",
            WheelSlot::Ctrl => "ctrl_wheel",
            WheelSlot::Alt => "alt_wheel",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WheelSlot::Plain => "Wheel",
            WheelSlot::Shift => "Shift+Wheel",
            WheelSlot::Ctrl => "Ctrl+Wheel",
            WheelSlot::Alt => "Alt+Wheel",
        }
    }

    /// The slot a file line names, if it names one.
    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == name)
    }

    /// The slot the wheel turns in with `mods` held; `None` for two or more.
    pub fn of(mods: egui::Modifiers) -> Option<Self> {
        match (mods.command || mods.ctrl, mods.shift, mods.alt) {
            (false, false, false) => Some(WheelSlot::Plain),
            (false, true, false) => Some(WheelSlot::Shift),
            (true, false, false) => Some(WheelSlot::Ctrl),
            (false, false, true) => Some(WheelSlot::Alt),
            _ => None,
        }
    }
}

/// What a notch of the wheel does, in whichever [`WheelSlot`] it sits.
/// Over the canvas, the Timeline and the mini timeline alike — except
/// [`WheelAction::PanTimeline`], which only the Timeline's tracks have.
#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub enum WheelAction {
    /// Step frames by the timeline's step size.
    Frames,
    /// Jump drawing to drawing, as Shift+A / Shift+S do.
    Drawings,
    /// Zoom the view about the pointer; over the tracks, widen the frames.
    Zoom,
    BrushSize,
    /// Walk the active layer up and down the stack.
    Layers,
    /// Scroll the Timeline's tracks sideways.
    PanTimeline,
    Nothing,
}

impl WheelAction {
    pub const ALL: [WheelAction; 7] = [
        WheelAction::Frames,
        WheelAction::Drawings,
        WheelAction::Zoom,
        WheelAction::BrushSize,
        WheelAction::Layers,
        WheelAction::PanTimeline,
        WheelAction::Nothing,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WheelAction::Frames => "Step frames",
            WheelAction::Drawings => "Jump drawings",
            WheelAction::Zoom => "Zoom",
            WheelAction::BrushSize => "Brush size",
            WheelAction::Layers => "Walk layers",
            WheelAction::PanTimeline => "Pan timeline",
            WheelAction::Nothing => "Nothing",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            WheelAction::Frames => {
                "Each notch steps by the timeline's step size (×N). Wheel down advances \
                 unless Invert timeline scroll is on."
            }
            WheelAction::Drawings => {
                "Each notch jumps to the next or previous drawing, skipping holds — the \
                 drawings Shift+A / Shift+S stop at, the linked layer's included."
            }
            WheelAction::Zoom => {
                "Over the canvas, zooms the view about the pointer. Over the Timeline, \
                 widens or narrows the frames."
            }
            WheelAction::BrushSize => "Each notch is one press of Brush size up / down.",
            WheelAction::Layers => "Wheel up selects the layer above, down the one below.",
            WheelAction::PanTimeline => {
                "Over the Timeline, scrolls the tracks sideways. Does nothing elsewhere."
            }
            WheelAction::Nothing => "The wheel does nothing with this held.",
        }
    }

    /// The value it is written as in `shortcuts.toml`.
    pub fn name(self) -> &'static str {
        match self {
            WheelAction::Frames => "frames",
            WheelAction::Drawings => "drawings",
            WheelAction::Zoom => "zoom",
            WheelAction::BrushSize => "brush_size",
            WheelAction::Layers => "layers",
            WheelAction::PanTimeline => "pan_timeline",
            WheelAction::Nothing => "nothing",
        }
    }

    /// A file value, read in any case. `""` and `none` mean nothing too, as
    /// they unbind a key.
    fn named(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Some(WheelAction::Nothing);
        }
        Self::ALL.into_iter().find(|a| a.name().eq_ignore_ascii_case(s))
    }
}

/// What the wheel does with nothing changed: frames, Shift for drawings, Ctrl
/// zooms as it always has over the tracks, and Alt pans them — the job Shift
/// had there before it went to the drawings.
fn default_wheel() -> BTreeMap<WheelSlot, WheelAction> {
    BTreeMap::from([
        (WheelSlot::Plain, WheelAction::Frames),
        (WheelSlot::Shift, WheelAction::Drawings),
        (WheelSlot::Ctrl, WheelAction::Zoom),
        (WheelSlot::Alt, WheelAction::PanTimeline),
    ])
}

// --- the map itself ---

/// Every action's combo, saved as `action = "Combo"` lines.
///
/// An action the user unbound is saved as `action = ""` and kept in
/// `unbound`, so loading doesn't hand it its default back. An action absent
/// from both maps is unbound too, but takes its default on the next load.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortcutMap {
    pub bindings: BTreeMap<Action, KeyCombo>,
    pub unbound: BTreeSet<Action>,
    /// Lines of the file that didn't read, as `(name, value)`: an action this
    /// build doesn't know, or a combo that doesn't parse. Its action keeps
    /// its default meanwhile, and saving leaves the line as written until the
    /// action is bound here — a typo in a hand edit is the user's to fix, not
    /// the app's to overwrite.
    pub unread: Vec<(String, String)>,
    /// What the wheel does in each slot, saved as `wheel = "frames"`,
    /// `shift_wheel = "drawings"` and so on. Always holds all four.
    pub wheel: BTreeMap<WheelSlot, WheelAction>,
    /// The action pies' wedges, saved as `pie_tools_wedges = "tool_pencil,
    /// tool_ink, …"` with `-` for an empty wedge. Holds every
    /// [`PieId::EDITABLE`] pie the user hasn't removed.
    pub pies: BTreeMap<PieId, Wedges>,
    /// The names the user gave pies, saved as `pie_tools_name = "Inking"`.
    /// A pie with none goes by [`PieId::label`].
    pub pie_names: BTreeMap<PieId, String>,
    /// The built-in pies the user removed, saved as one line,
    /// `pies_removed = "tools, sizes"`.
    pub pies_removed: BTreeSet<PieId>,
}

/// The line the removed built-in pies are saved as.
const PIES_REMOVED_KEY: &str = "pies_removed";

/// The removed built-in pies as their line says them: keys, commas between.
fn pies_removed_text(removed: &BTreeSet<PieId>) -> String {
    removed.iter().map(|p| p.key()).collect::<Vec<_>>().join(", ")
}

/// A `pies_removed` line read back. A name that isn't a built-in pie is
/// skipped, with a warning.
fn parse_pies_removed(text: &str) -> BTreeSet<PieId> {
    let mut out = BTreeSet::new();
    for k in text.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        match PieId::from_key(k).filter(|p| !p.is_custom()) {
            Some(p) => {
                out.insert(p);
            }
            None => log::warn!("shortcuts: {PIES_REMOVED_KEY} names {k:?}, not a built-in pie; skipped"),
        }
    }
    out
}

impl Serialize for ShortcutMap {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut out: BTreeMap<Action, String> =
            self.bindings.iter().map(|(&a, c)| (a, c.display())).collect();
        for &a in &self.unbound {
            out.insert(a, String::new());
        }
        let removed = usize::from(!self.pies_removed.is_empty());
        let mut m =
            ser.serialize_map(Some(out.len() + self.wheel.len() + self.pies.len() + self.pie_names.len() + removed))?;
        for (a, c) in &out {
            m.serialize_entry(a, c)?;
        }
        for (slot, a) in &self.wheel {
            m.serialize_entry(slot.key(), a.name())?;
        }
        for (pie, w) in &self.pies {
            m.serialize_entry(&pie.wedges_key(), &wedges_text(w, key_of))?;
        }
        for (pie, name) in &self.pie_names {
            m.serialize_entry(&pie.name_key(), name)?;
        }
        if !self.pies_removed.is_empty() {
            m.serialize_entry(PIES_REMOVED_KEY, &pies_removed_text(&self.pies_removed))?;
        }
        m.end()
    }
}

impl<'de> Deserialize<'de> for ShortcutMap {
    /// Entry by entry, so one line naming an action that no longer exists, or
    /// a combo that doesn't parse, costs that line rather than every binding.
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        /// A value as written: text, or anything else TOML allows, which
        /// costs only its own line.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Text(String),
            Other(serde::de::IgnoredAny),
        }
        let raw: BTreeMap<String, Raw> = BTreeMap::deserialize(de)?;
        let mut map = ShortcutMap {
            bindings: BTreeMap::new(),
            unbound: BTreeSet::new(),
            unread: Vec::new(),
            wheel: BTreeMap::new(),
            pies: BTreeMap::new(),
            pie_names: BTreeMap::new(),
            pies_removed: BTreeSet::new(),
        };
        for (name, value) in raw {
            let Raw::Text(combo) = value else {
                log::warn!("shortcuts: {name} isn't text, skipped");
                map.unread.push((name, "(not text)".into()));
                continue;
            };
            if name == PIES_REMOVED_KEY {
                map.pies_removed = parse_pies_removed(&combo);
                continue;
            }
            if let Some(pie) = PieId::from_name_key(&name) {
                map.set_pie_name(pie, &combo);
                continue;
            }
            if let Some(pie) = PieId::from_wedges_key(&name) {
                match parse_wedges(&combo, action_named) {
                    Some(w) => {
                        map.pies.insert(pie, w);
                    }
                    None => {
                        log::warn!("shortcuts: bad wedges {combo:?} for {name}, using the default");
                        map.unread.push((name, combo));
                    }
                }
                continue;
            }
            if let Some(slot) = WheelSlot::named(&name) {
                match WheelAction::named(&combo) {
                    Some(a) => {
                        map.wheel.insert(slot, a);
                    }
                    None => {
                        log::warn!("shortcuts: bad wheel action {combo:?} for {name}, using the default");
                        map.unread.push((name, combo));
                    }
                }
                continue;
            }
            let Some(action) = action_named(&name) else {
                log::warn!("shortcuts: unknown action {name:?}, skipped");
                map.unread.push((name, combo));
                continue;
            };
            let c = combo.trim();
            if c.is_empty() || c.eq_ignore_ascii_case("none") {
                map.unbound.insert(action);
            } else if let Some(c) = parse_combo(c) {
                map.bindings.insert(action, c);
            } else {
                log::warn!("shortcuts: bad combo {combo:?} for {name}, using the default");
                map.unread.push((name, combo));
            }
        }
        Ok(map)
    }
}

impl Default for ShortcutMap {
    fn default() -> Self {
        use egui::Key as K;
        let mut b = BTreeMap::new();
        // Left-cluster tools.
        b.insert(Action::ToolPencil, KeyCombo::plain(K::Q));
        b.insert(Action::ToolInk, KeyCombo::plain(K::W));
        b.insert(Action::ToolEraser, KeyCombo::plain(K::E));
        b.insert(Action::ToolFill, KeyCombo::plain(K::R));
        // Round the pen slots: the shifted siblings of the first two.
        b.insert(Action::PenPrev, KeyCombo::shift(K::Q));
        b.insert(Action::PenNext, KeyCombo::shift(K::W));
        // One picker now: it samples the canvas and anything behind the window.
        b.insert(Action::PickScreenColor, KeyCombo::plain(K::C));
        b.insert(Action::ToolShape, KeyCombo::plain(K::G));
        b.insert(Action::ToolTracker, KeyCombo::plain(K::X));
        // Y is the only free key left in the left cluster (see module docs).
        b.insert(Action::ToolLasso, KeyCombo::plain(K::Y));
        // Perspective grid: the G family, beside the Shape tool it guides.
        b.insert(Action::ToolPerspective, KeyCombo::shift(K::G));
        b.insert(Action::TogglePerspectiveGrid, KeyCombo::shift_alt(K::G));
        b.insert(Action::TogglePerspectiveSnap, KeyCombo::ctrl_shift(K::G));
        b.insert(Action::PerspectiveNextGrid, KeyCombo::alt(K::G));
        // Frame navigation: A / S.
        b.insert(Action::FramePrev, KeyCombo::plain(K::A));
        b.insert(Action::FrameNext, KeyCombo::plain(K::S));
        // Jump drawing-to-drawing, skipping holds: the shifted siblings of the
        // plain frame step above.
        b.insert(Action::KeyJumpPrev, KeyCombo::shift(K::A));
        b.insert(Action::KeyJumpNext, KeyCombo::shift(K::S));
        // Frame mutate: D / F / Shift+F.
        b.insert(Action::FrameAdd, KeyCombo::plain(K::D));
        b.insert(Action::FrameDuplicate, KeyCombo::plain(K::F));
        b.insert(Action::FrameDelete, KeyCombo::shift(K::F));
        // Playback / onion.
        b.insert(Action::PlayPause, KeyCombo::plain(K::Space));
        b.insert(Action::PlayPauseHere, KeyCombo::shift(K::Space));
        // The loop's two ends on the bracket that looks like each; plain,
        // the brackets are the brush's size.
        b.insert(Action::LoopStartHere, KeyCombo::ctrl(K::OpenBracket));
        b.insert(Action::LoopEndHere, KeyCombo::ctrl(K::CloseBracket));
        b.insert(Action::LoopPicked, KeyCombo::plain(K::L));
        b.insert(Action::OnionToggle, KeyCombo::plain(K::O));
        // Layers.
        b.insert(Action::LayerAdd, KeyCombo::plain(K::T));
        b.insert(Action::LayerDelete, KeyCombo::shift(K::T));
        // Ctrl+G groups, as in Krita and Photoshop.
        b.insert(Action::LayerGroup, KeyCombo::ctrl(K::G));
        b.insert(Action::LayerToggleVisible, KeyCombo::plain(K::V));
        b.insert(Action::LayerLast, KeyCombo::plain(K::Z));
        // Shifted sibling of the layer jump: push every other layer back.
        b.insert(Action::FadeOthersToggle, KeyCombo::shift(K::Z));
        // Walk the stack: W above S, the vertical pair beside the A / S frame
        // step. Alt keeps them off the tools; Shift goes all the way, Ctrl
        // carries the layer along.
        b.insert(Action::LayerSelectAbove, KeyCombo::alt(K::W));
        b.insert(Action::LayerSelectBelow, KeyCombo::alt(K::S));
        b.insert(Action::LayerSelectTop, KeyCombo::shift_alt(K::W));
        b.insert(Action::LayerSelectBottom, KeyCombo::shift_alt(K::S));
        b.insert(Action::LayerMoveUp, KeyCombo::ctrl_alt(K::W));
        b.insert(Action::LayerMoveDown, KeyCombo::ctrl_alt(K::S));
        // Alt+digit picks a row; the plain digits stay the x-sheet keys.
        let digits = [
            K::Num1,
            K::Num2,
            K::Num3,
            K::Num4,
            K::Num5,
            K::Num6,
            K::Num7,
            K::Num8,
            K::Num9,
        ];
        let picks = [
            Action::LayerPick1,
            Action::LayerPick2,
            Action::LayerPick3,
            Action::LayerPick4,
            Action::LayerPick5,
            Action::LayerPick6,
            Action::LayerPick7,
            Action::LayerPick8,
            Action::LayerPick9,
        ];
        for (a, k) in picks.into_iter().zip(digits) {
            b.insert(a, KeyCombo::alt(k));
        }
        // Photoshop's keys for both.
        b.insert(
            Action::LayerClipToggle,
            KeyCombo {
                key: Some(K::G),
                ctrl: true,
                shift: false,
                alt: true,
            },
        );
        b.insert(Action::LayerAlphaLockToggle, KeyCombo::plain(K::Slash));
        // Windows' rename key.
        b.insert(Action::LayerRename, KeyCombo::plain(K::F2));
        // X-sheet keys: 1 / 2 / 3 / 4 (numeric row, left side).
        b.insert(Action::KeyBlank, KeyCombo::plain(K::Num1));
        b.insert(Action::KeyCopy, KeyCombo::plain(K::Num2));
        b.insert(Action::Hold, KeyCombo::plain(K::Num3));
        b.insert(Action::KeyInbetween, KeyCombo::plain(K::Num4));
        // Brush size — bracket keys (Photoshop / Krita convention).
        b.insert(Action::SizeDown, KeyCombo::plain(K::OpenBracket));
        b.insert(Action::SizeUp, KeyCombo::plain(K::CloseBracket));
        // Smoothing, for the pen in hand.
        b.insert(Action::StabilizerToggle, KeyCombo::plain(K::U));
        b.insert(Action::SmoothingCycle, KeyCombo::shift(K::U));
        // History.
        b.insert(Action::Undo, KeyCombo::ctrl(K::Z));
        b.insert(Action::Redo, KeyCombo::ctrl(K::Y));
        // Cell clear.
        b.insert(Action::ClearCell, KeyCombo::plain(K::Backspace));
        // Paste clipboard image as a background layer. Moved off Ctrl+V when
        // the pixel selection took the standard clipboard keys; `load` migrates
        // an existing binding (see below).
        b.insert(Action::PasteImage, KeyCombo::ctrl_shift(K::V));
        // Backdrop toggle.
        // Hide / show all floating panels.
        b.insert(Action::TogglePanels, KeyCombo::plain(K::Tab));
        // Mini timeline bar (shown when panels are hidden).
        b.insert(Action::ToggleMiniTimeline, KeyCombo::plain(K::M));
        // Canvas view resets.
        b.insert(Action::ZoomReset, KeyCombo::plain(K::Num0));
        b.insert(Action::PanReset, KeyCombo::plain(K::H));
        b.insert(Action::RotateReset, KeyCombo::plain(K::J));
        // Mirror the view — a drawing check, never applied to the document.
        // N, under the view resets above: F and Shift+F are the frame keys.
        b.insert(Action::FlipHorizontal, KeyCombo::plain(K::N));
        b.insert(Action::FlipVertical, KeyCombo::shift(K::N));
        // Drawing in mirror: F for flip, with the Alt the frame keys leave.
        b.insert(Action::SymmetryLeftRight, KeyCombo::alt(K::F));
        b.insert(Action::SymmetryTopBottom, KeyCombo::shift_alt(K::F));
        // Pixel selection takes the standard clipboard keys.
        b.insert(Action::SelectionCut, KeyCombo::ctrl(K::X));
        b.insert(Action::SelectionCopy, KeyCombo::ctrl(K::C));
        b.insert(Action::SelectionPaste, KeyCombo::ctrl(K::V));
        b.insert(Action::SelectionDelete, KeyCombo::plain(K::Delete));
        b.insert(Action::SelectionDeselect, KeyCombo::ctrl(K::D));
        b.insert(Action::SelectAll, KeyCombo::ctrl(K::A));
        b.insert(Action::SelectInvert, KeyCombo::ctrl_shift(K::I));
        // Shift+ the Clear cell key: `matches` compares modifiers exactly, so
        // this never also clears.
        b.insert(Action::SelectionFill, KeyCombo::shift(K::Backspace));
        // Selection modes, held as a selection drag starts. Shift alone pans
        // and Alt alone rotates, so these take the combos nothing else uses;
        // Shift+Alt intersecting is Krita's own.
        b.insert(Action::SelModeAdd, KeyCombo::modifier_only(true, true, false));
        b.insert(Action::SelModeSubtract, KeyCombo::modifier_only(true, false, true));
        b.insert(Action::SelModeIntersect, KeyCombo::modifier_only(false, true, true));
        // The Fill lasso's holds share them: removing is erasing, and the
        // Lasso tool never sees these, nor the Fill tool those.
        b.insert(Action::FillLassoErase, KeyCombo::modifier_only(true, false, true));
        b.insert(Action::FillLassoEnclose, KeyCombo::modifier_only(true, true, false));
        b.insert(Action::FillPolygonSnap, KeyCombo::modifier_only(false, true, true));
        // Delete shares its key with the pixel selection's erase; a live pixel
        // selection claims the press (see the dispatch loop in `app`).
        b.insert(Action::TrackClear, KeyCombo::plain(K::Delete));
        b.insert(Action::TrackCloseGap, KeyCombo::ctrl(K::Delete));
        // The drawing clipboard moves a whole cell between frames or layers;
        // Alt keeps it clear of the pixel selection above.
        b.insert(Action::CellCut, KeyCombo::alt(K::X));
        b.insert(Action::CellCopy, KeyCombo::alt(K::C));
        b.insert(Action::CellPaste, KeyCombo::alt(K::V));
        // Project file. Save overwrites the current file once there is one;
        // Save As always prompts. `matches` compares modifiers exactly, so
        // Ctrl+Shift+S never also fires Save.
        b.insert(Action::SaveProject, KeyCombo::ctrl(K::S));
        b.insert(Action::SaveProjectAs, KeyCombo::ctrl_shift(K::S));
        b.insert(Action::OpenProject, KeyCombo::ctrl(K::O));
        // CopyFrame starts unbound: Ctrl+C is the selection's, and the File
        // menu has it.
        // Canvas navigation gestures (held during a canvas drag).
        b.insert(Action::CanvasZoom, KeyCombo::modifier_only(true, false, false));
        b.insert(Action::CanvasPan, KeyCombo::modifier_only(false, true, false));
        b.insert(
            Action::CanvasRotate,
            KeyCombo::modifier_only(false, false, true),
        );
        // Mid-drag, on the same keys: by then those have done their job.
        b.insert(Action::ShapeMove, KeyCombo::plain(K::Space));
        b.insert(Action::ShapeCentre, KeyCombo::modifier_only(false, false, true));
        // Layer transform editing.
        b.insert(Action::LayerTransformToggle, KeyCombo::plain(K::B));
        b.insert(Action::TransformKeyAdd, KeyCombo::plain(K::K));
        b.insert(Action::TransformKeyDelete, KeyCombo::shift(K::K));
        // Camera — shifted/ctrl'd siblings of the layer-transform binds above,
        // since the left cluster has no plain keys left.
        b.insert(Action::CameraEditToggle, KeyCombo::shift(K::B));
        b.insert(Action::CameraKeyAdd, KeyCombo::ctrl(K::K));
        b.insert(Action::CameraKeyDelete, KeyCombo::ctrl_shift(K::K));
        b.insert(Action::CameraLookThrough, KeyCombo::shift(K::V));
        // CameraBoxToggle, CameraKeyPrev and CameraKeyNext start unbound:
        // every key near the camera binds is taken, and the panel has a
        // checkbox or a button for each.
        Self {
            bindings: b,
            unbound: BTreeSet::new(),
            unread: Vec::new(),
            wheel: default_wheel(),
            pies: PieId::EDITABLE.into_iter().map(|p| (p, p.defaults())).collect(),
            pie_names: BTreeMap::new(),
            pies_removed: BTreeSet::new(),
        }
    }
}

/// The action a file line names, if any.
fn action_named(name: &str) -> Option<Action> {
    use serde::de::IntoDeserializer;
    let a: Result<Action, serde::de::value::Error> = Action::deserialize(name.into_deserializer());
    a.ok()
}

/// The name an action's line goes by in the file.
fn key_of(action: Action) -> String {
    match toml::Value::try_from(action) {
        Ok(toml::Value::String(s)) => s,
        _ => format!("{action:?}"),
    }
}

impl ShortcutMap {
    /// Pie `pie`'s wedges: the user's for an action pie, and none for the
    /// two that fill themselves.
    pub fn pie(&self, pie: PieId) -> Wedges {
        self.pies.get(&pie).copied().unwrap_or_else(|| pie.defaults())
    }

    /// Whether `pie` is there to open: a built-in one unless removed, and a
    /// custom one once added.
    pub fn pie_exists(&self, pie: PieId) -> bool {
        if pie.is_custom() {
            self.pies.contains_key(&pie)
        } else {
            !self.pies_removed.contains(&pie)
        }
    }

    /// How many pies there are to open, built-in and custom.
    pub fn pie_count(&self) -> usize {
        PieId::ALL.into_iter().filter(|&p| self.pie_exists(p)).count() + self.custom_pies().len()
    }

    /// The custom pies added, in slot order.
    pub fn custom_pies(&self) -> Vec<PieId> {
        self.pies.keys().copied().filter(|p| p.is_custom()).collect()
    }

    /// The name an action goes by in Settings: a pie key's says the name
    /// the user gave its pie.
    pub fn action_label(&self, action: Action) -> String {
        match PieId::of_action(action) {
            Some(p) => format!("Pie: {}", self.pie_name(p)),
            None => action.label().to_string(),
        }
    }

    /// The name `pie` goes by: the user's, or its own.
    pub fn pie_name(&self, pie: PieId) -> String {
        self.pie_names.get(&pie).cloned().unwrap_or_else(|| pie.label().to_string())
    }

    /// Name `pie` `name`, trimmed and cut to [`PIE_NAME_MAX`]. An empty
    /// name, or its own, takes the user's away.
    pub fn set_pie_name(&mut self, pie: PieId, name: &str) {
        let name: String = name.trim().chars().take(PIE_NAME_MAX).collect();
        if name.is_empty() || name == pie.label() {
            self.pie_names.remove(&pie);
        } else {
            self.pie_names.insert(pie, name);
        }
    }

    /// A new custom pie in the first free slot, holding `wedges`, named
    /// `name` if given. `None` when every slot is taken.
    pub fn add_pie(&mut self, wedges: Wedges, name: Option<&str>) -> Option<PieId> {
        let pie = PieId::customs().find(|p| !self.pies.contains_key(p))?;
        self.pies.insert(pie, wedges);
        if let Some(n) = name {
            self.set_pie_name(pie, n);
        }
        Some(pie)
    }

    /// Take `pie` away: its wedges, its name and its key. A built-in one is
    /// marked removed, to come back with [`ShortcutMap::add_back_pie`]. The
    /// last pie left stays. Returns whether it went.
    pub fn remove_pie(&mut self, pie: PieId) -> bool {
        if !self.pie_exists(pie) || self.pie_count() <= 1 {
            return false;
        }
        if !pie.is_custom() {
            self.pies_removed.insert(pie);
        }
        self.pies.remove(&pie);
        self.pie_names.remove(&pie);
        self.bindings.remove(&pie.action());
        self.unbound.remove(&pie.action());
        true
    }

    /// The built-in pies removed, in Settings order.
    pub fn removed_pies(&self) -> Vec<PieId> {
        PieId::ALL.into_iter().filter(|p| self.pies_removed.contains(p)).collect()
    }

    /// A removed built-in `pie` back as it came, wedges and name. Its key
    /// is the user's to set again.
    pub fn add_back_pie(&mut self, pie: PieId) {
        if self.pies_removed.remove(&pie) {
            self.reset_pie(pie);
        }
    }

    /// Put `action` on wedge `i` of `pie`, or empty it with `None`. An
    /// action already on another wedge of the same pie moves here, so no
    /// pie holds one twice.
    pub fn set_wedge(&mut self, pie: PieId, i: usize, action: Option<Action>) {
        if !pie.editable() || !self.pie_exists(pie) || i >= crate::input::pie::WEDGES {
            return;
        }
        let w = self.pies.entry(pie).or_insert_with(|| pie.defaults());
        if let Some(a) = action {
            for slot in w.iter_mut() {
                if *slot == Some(a) {
                    *slot = None;
                }
            }
        }
        w[i] = action;
    }

    /// A built-in `pie`'s wedges and name back as they came.
    pub fn reset_pie(&mut self, pie: PieId) {
        if !self.pie_exists(pie) || pie.is_custom() {
            return;
        }
        if pie.editable() {
            self.pies.insert(pie, pie.defaults());
        }
        self.pie_names.remove(&pie);
    }

    pub fn get(&self, action: Action) -> Option<KeyCombo> {
        self.bindings.get(&action).copied()
    }
    pub fn set(&mut self, action: Action, combo: KeyCombo) {
        self.bindings.insert(action, combo);
        self.unbound.remove(&action);
        self.forget_unread(action);
    }

    /// Bound here now: the file's unreadable line for it can go.
    fn forget_unread(&mut self, action: Action) {
        let key = key_of(action);
        self.unread.retain(|(name, _)| *name != key);
    }

    /// What the wheel does with `mods` held. Two modifiers or more: nothing.
    pub fn wheel_action(&self, mods: egui::Modifiers) -> WheelAction {
        WheelSlot::of(mods)
            .and_then(|s| self.wheel.get(&s).copied())
            .unwrap_or(WheelAction::Nothing)
    }

    /// The slot holding `action`, if one does — the first, if several.
    pub fn wheel_slot_of(&self, action: WheelAction) -> Option<WheelSlot> {
        self.wheel.iter().find(|(_, &a)| a == action).map(|(&s, _)| s)
    }

    /// Put `action` in `slot`. The file's unreadable line for the slot can
    /// go, as a rebind's does.
    pub fn set_wheel(&mut self, slot: WheelSlot, action: WheelAction) {
        self.wheel.insert(slot, action);
        self.unread.retain(|(name, _)| name != slot.key());
    }

    /// Unbind `action`, for good: it stays unbound across a save and load
    /// rather than taking its default back.
    pub fn clear(&mut self, action: Action) {
        self.bindings.remove(&action);
        self.unbound.insert(action);
        self.forget_unread(action);
    }

    /// The drag gesture held right now, with the combo that holds it. A combo
    /// with a key beats one of bare modifiers (Ctrl+Space over Ctrl); between
    /// equals, [`HOLD_DRAGS`] order decides.
    pub fn held_drag(&self, i: &egui::InputState) -> Option<(Action, KeyCombo)> {
        let held = HOLD_DRAGS
            .iter()
            .filter_map(|&a| Some((a, self.get(a)?)))
            .filter(|(_, c)| c.held(i));
        let mut best: Option<(Action, KeyCombo)> = None;
        for (a, c) in held {
            if best.map_or(true, |(_, b)| b.key.is_none() && c.key.is_some()) {
                best = Some((a, c));
            }
        }
        best
    }

    /// The keys the mid-drag holds are on. While a shape or box is being
    /// dragged, a press bound to one of them is theirs, not the press's.
    pub fn mid_drag_keys(&self) -> Vec<egui::Key> {
        self.bindings
            .iter()
            .filter(|(a, _)| a.is_mid_drag())
            .filter_map(|(_, c)| c.key)
            .collect()
    }

    /// Whether `action`'s hold is down now, extra modifiers allowed: Shift
    /// going down on top to square the box mustn't let go of the move.
    pub fn still_held(&self, action: Action, i: &egui::InputState) -> bool {
        self.get(action).is_some_and(|c| c.still_held(i))
    }

    /// Keys some hold binding uses. A press on one fires only on its first
    /// key-down, never on the auto-repeat that holding it sends.
    pub(crate) fn hold_keys(&self) -> Vec<egui::Key> {
        self.bindings
            .iter()
            .filter(|(a, _)| a.is_hold())
            .filter_map(|(_, c)| c.key)
            .collect()
    }

    /// Every binding that shares its combo with something, keyed by the
    /// action whose row shows it. Clean bindings are absent.
    pub fn clashes(&self) -> BTreeMap<Action, Vec<Clash>> {
        let mut out: BTreeMap<Action, Vec<Clash>> = BTreeMap::new();
        for (&a, &ca) in &self.bindings {
            for (&b, &cb) in &self.bindings {
                if a != b && ca == cb {
                    let c = match shared_on_purpose(a, b) {
                        Some(why) => Clash::Shared(b, why),
                        None => Clash::Action(b),
                    };
                    out.entry(a).or_default().push(c);
                }
            }
            if let Some(why) = builtin_clash(a, ca) {
                out.entry(a).or_default().push(Clash::Builtin(why));
            }
        }
        out
    }

    /// How many bindings have a real conflict (notes don't count).
    pub fn conflict_count(&self) -> usize {
        self.clashes()
            .values()
            .filter(|v| v.iter().any(|c| c.is_conflict()))
            .count()
    }

    /// Returns every action that has fired this frame. Also Ctrl+Shift+Z is
    /// treated as an alias for Redo because that's the muscle-memory shortcut
    /// on most apps.
    pub fn poll_actions(&self, ctx: &egui::Context) -> Vec<Action> {
        let hold_keys = self.hold_keys();
        ctx.input(|i| {
            let mut out: Vec<Action> = Vec::new();
            for (&action, combo) in &self.bindings {
                // Held, not pressed: the drag gestures and selection modes.
                if action.is_hold() {
                    continue;
                }
                if !combo.matches(i) {
                    continue;
                }
                // With Space held for a pan, pressing Ctrl turns Space's
                // auto-repeat into Ctrl+Space, which would fire whatever is
                // there on every repeat. Only a real key-down counts.
                if combo.key.is_some_and(|k| hold_keys.contains(&k)) && !fresh_press(i, combo) {
                    continue;
                }
                if action.fires_once() && !fresh_press(i, combo) {
                    continue;
                }
                out.push(action);
            }
            // Ctrl+Shift+Z alias for Redo, regardless of user map.
            if i.modifiers.ctrl
                && i.modifiers.shift
                && i.key_pressed(egui::Key::Z)
                && !out.contains(&Action::Redo)
            {
                out.push(Action::Redo);
            }
            out
        })
    }

    /// [`ShortcutMap::poll_actions`] for a frame where a widget has keyboard
    /// focus: only what is bound to one of [`FOCUS_PASS_KEYS`].
    pub fn poll_focused(&self, ctx: &egui::Context) -> Vec<Action> {
        ctx.input(|i| {
            self.bindings
                .iter()
                .filter(|(_, c)| c.key.is_some_and(|k| FOCUS_PASS_KEYS.contains(&k)))
                .filter(|(_, c)| c.matches(i))
                .map(|(&a, _)| a)
                .collect()
        })
    }
}

/// This app's config folder. Everything the app persists across runs lives
/// here — shortcuts, and eframe's UI-layout state (see `main.rs`).
pub fn config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("animator-app"))
}

/// Path to the persisted shortcuts file.
///
/// None under test. A test's `AppState` loads and saves like the app's, so a
/// test that rebinds a key saved its map — the defaults it started from —
/// over the real keymap of whoever ran `cargo test`, and every test read
/// that file for its bindings. Tests that want a file bring their own path
/// (`ensure_at`, `save_at`).
fn config_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    config_dir().map(|d| d.join("shortcuts.toml"))
}

/// The saved shortcuts, and why the file didn't load if it didn't — the
/// defaults stand in then, and nothing is saved over the file until it reads.
pub fn load() -> (ShortcutMap, Option<String>) {
    match read_file() {
        Some(Ok(map)) => (map, None),
        Some(Err(e)) => {
            log::warn!("shortcuts.toml parse failed ({e}); using defaults");
            (ShortcutMap::default(), Some(e))
        }
        None => (ShortcutMap::default(), None),
    }
}

/// A saved shortcuts file, migrated, with defaults for whatever it doesn't
/// mention. Defaults throughout when it can't be read.
#[cfg(test)]
pub fn load_from_str(text: &str) -> ShortcutMap {
    parse(text).unwrap_or_else(|e| {
        log::warn!("shortcuts.toml parse failed ({e}); using defaults");
        ShortcutMap::default()
    })
}

/// [`load_from_str`], or why the text can't be read.
pub fn parse(text: &str) -> Result<ShortcutMap, String> {
    match toml::from_str::<ShortcutMap>(text) {
        Ok(mut map) => {
            // Migration: the in-canvas eyedropper was folded into the screen
            // picker. Drop the retired binding, and hand its key to the picker
            // that replaced it unless the user had already rebound that one.
            // Retired with the checker backdrop: nothing to hand on.
            map.bindings.remove(&Action::ToggleCheckerBg);
            map.unbound.remove(&Action::ToggleCheckerBg);
            if let Some(old) = map.bindings.remove(&Action::ToolColorPicker) {
                let picker = map.bindings.get(&Action::PickScreenColor).copied();
                if picker.is_none() || picker == Some(KeyCombo::shift(egui::Key::C)) {
                    map.bindings.insert(Action::PickScreenColor, old);
                }
            }
            // Migration: Ctrl+V now pastes a pixel selection. Move an existing
            // PasteImage binding off it so the two don't both fire — in a file
            // from before selections, that is: one that names selection_paste
            // was saved since, and Ctrl+V there is the user's choice.
            let selections_known = map.bindings.contains_key(&Action::SelectionPaste)
                || map.unbound.contains(&Action::SelectionPaste)
                || map.unread.iter().any(|(n, _)| *n == key_of(Action::SelectionPaste));
            if !selections_known
                && map.bindings.get(&Action::PasteImage) == Some(&KeyCombo::ctrl(egui::Key::V))
            {
                map.bindings
                    .insert(Action::PasteImage, KeyCombo::ctrl_shift(egui::Key::V));
            }
            // Migration: Ctrl+G became "group layers", and the perspective
            // grid toggle moved off it. A file from before keeps its grid on
            // Ctrl+G, and grouping starts unbound there instead of clashing.
            let grid_on_ctrl_g = map.bindings.get(&Action::TogglePerspectiveGrid)
                == Some(&KeyCombo::ctrl(egui::Key::G));
            if grid_on_ctrl_g && !map.bindings.contains_key(&Action::LayerGroup) && !map.unbound.contains(&Action::LayerGroup)
            {
                map.unbound.insert(Action::LayerGroup);
            }
            // Merge in any missing defaults so newly added actions are bound,
            // except where the user unbound one on purpose.
            let mut full = ShortcutMap::default();
            for (a, c) in map.bindings {
                full.set(a, c);
            }
            for a in map.unbound {
                full.clear(a);
            }
            full.unread = map.unread;
            full.wheel.extend(map.wheel);
            full.pies.extend(map.pies);
            full.pie_names.extend(map.pie_names);
            // A removed built-in pie keeps no wedges, so its line goes.
            for p in &map.pies_removed {
                full.pies.remove(p);
                full.pie_names.remove(p);
            }
            full.pies_removed = map.pies_removed;
            Ok(full)
        }
        Err(e) => Err(e.message().to_string()),
    }
}

/// The shortcuts file as it is on disk now; `None` when there isn't one.
/// For picking up edits made to it outside the app.
pub fn read_file() -> Option<Result<ShortcutMap, String>> {
    let text = std::fs::read_to_string(config_path()?).ok()?;
    Some(parse(&text))
}

/// The shortcuts file's path, written out from `map` first if it isn't
/// there yet — a fresh install has none until a binding changes — so an
/// editor opens on every binding.
pub fn ensure_file(map: &ShortcutMap) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    let path = config_path().ok_or_else(|| Error::new(ErrorKind::NotFound, "no config folder"))?;
    ensure_at(&path, map)?;
    Ok(path)
}

/// [`ensure_file`] at `path`.
fn ensure_at(path: &std::path::Path, map: &ShortcutMap) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if !path.exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(map).map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
        std::fs::write(path, text)?;
    }
    Ok(())
}

/// Open `path` with whatever the system opens that kind of file with.
pub fn open_file(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let program = "explorer";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let program = "xdg-open";
    // Not waited on: explorer exits non-zero even when it opened the file.
    std::process::Command::new(program).arg(path).spawn().map(drop)
}

pub fn save(map: &ShortcutMap) {
    let Some(path) = config_path() else {
        log::warn!("no config dir; shortcuts not saved");
        return;
    };
    match save_at(&path, map) {
        Ok(()) => log::info!("Saved shortcuts → {}", path.display()),
        Err(e) => log::warn!("shortcut save failed: {e}"),
    }
}

/// Write `map` to the file at `path`, editing it in place when there is one
/// (see [`save_text`]). A file that isn't TOML at all is left alone: it is a
/// hand edit half done, and the user's to finish.
fn save_at(path: &std::path::Path, map: &ShortcutMap) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let text = match std::fs::read_to_string(path) {
        Ok(old) => save_text(&old, map).ok_or_else(|| {
            Error::new(ErrorKind::InvalidData, "shortcuts.toml doesn't read; not written over")
        })?,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            toml::to_string_pretty(map).map_err(|e| Error::new(ErrorKind::InvalidData, e))?
        }
        Err(e) => return Err(e),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)
}

/// `old`, the file as it stands, with `map` written into it: only the lines
/// whose binding differs change, so comments, order, spelling (`ctrl+z`) and
/// lines this build can't read all stay as the user wrote them. `None` when
/// `old` isn't TOML.
fn save_text(old: &str, map: &ShortcutMap) -> Option<String> {
    let mut doc: toml_edit::DocumentMut = old.parse().ok()?;
    let mut want: BTreeMap<String, String> =
        map.bindings.iter().map(|(&a, c)| (key_of(a), c.display())).collect();
    for &a in &map.unbound {
        want.insert(key_of(a), String::new());
    }
    for (slot, a) in &map.wheel {
        want.insert(slot.key().to_string(), a.name().to_string());
    }
    for (pie, w) in &map.pies {
        want.insert(pie.wedges_key(), wedges_text(w, key_of));
    }
    for (pie, name) in &map.pie_names {
        want.insert(pie.name_key(), name.clone());
    }
    if !map.pies_removed.is_empty() {
        want.insert(PIES_REMOVED_KEY.to_string(), pies_removed_text(&map.pies_removed));
    }
    let keep: BTreeSet<&str> = map.unread.iter().map(|(n, _)| n.as_str()).collect();
    // Actions the map no longer mentions (a reset dropped them). A name that
    // isn't an action is not ours to remove.
    let stale: Vec<String> = doc
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| {
            !want.contains_key(k)
                && !keep.contains(k.as_str())
                && (action_named(k).is_some()
                    || PieId::from_wedges_key(k).is_some()
                    || PieId::from_name_key(k).is_some()
                    || k == PIES_REMOVED_KEY)
        })
        .collect();
    for k in stale {
        doc.remove(&k);
    }
    let same = |key: &str, written: &str, want: &str| {
        if PieId::from_name_key(key).is_some() {
            return written == want;
        }
        if key == PIES_REMOVED_KEY {
            return parse_pies_removed(written) == parse_pies_removed(want);
        }
        if PieId::from_wedges_key(key).is_some() {
            return parse_wedges(written, action_named).is_some_and(|w| Some(w) == parse_wedges(want, action_named));
        }
        if WheelSlot::named(key).is_some() {
            return WheelAction::named(written).is_some_and(|w| Some(w) == WheelAction::named(want));
        }
        let unbound = |s: &str| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("none");
        (unbound(written) && unbound(want))
            || (!unbound(want) && parse_combo(written.trim()).is_some_and(|c| Some(c) == parse_combo(want)))
    };
    for (k, v) in &want {
        if keep.contains(k.as_str()) {
            continue;
        }
        if !doc.get(k).and_then(|i| i.as_str()).is_some_and(|w| same(k, w, v)) {
            doc[k.as_str()] = toml_edit::value(v.as_str());
        }
    }
    Some(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test suite has no shortcuts file: nothing of the user's to read,
    /// and nowhere for a rebind in a test to be saved over it.
    #[test]
    fn tests_never_reach_the_users_shortcuts_file() {
        assert_eq!(config_path(), None);
        assert!(read_file().is_none());
        assert_eq!(load(), (ShortcutMap::default(), None));
        assert!(ensure_file(&ShortcutMap::default()).is_err());
        // Saving is a no-op rather than a write.
        save(&ShortcutMap::default());
    }

    /// Opening the file on a fresh install writes it out first, with every
    /// binding in it; an existing file — the user's edits — is left as it is.
    #[test]
    fn the_shortcuts_file_is_written_only_when_missing() {
        let dir = std::env::temp_dir().join(format!("animator-keymap-{}", std::process::id()));
        let path = dir.join("nested").join("shortcuts.toml");
        let _ = std::fs::remove_dir_all(&dir);
        let mut map = ShortcutMap::default();
        map.clear(Action::Undo);
        ensure_at(&path, &map).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(parse(&written).unwrap(), map);
        std::fs::write(&path, "undo = \"Ctrl+U\"
").unwrap();
        ensure_at(&path, &ShortcutMap::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "undo = \"Ctrl+U\"
");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file that doesn't read says why, rather than quietly turning into
    /// the defaults — which a reload would then save over the user's file.
    #[test]
    fn a_broken_shortcuts_file_is_an_error_not_the_defaults() {
        assert!(parse("undo = [").is_err());
        assert_eq!(parse("").unwrap(), ShortcutMap::default());
        assert_eq!(load_from_str("undo = ["), ShortcutMap::default());
        // And it isn't saved over: the half-done edit is the user's to finish.
        let dir = std::env::temp_dir().join(format!("animator-keymap-broken-{}", std::process::id()));
        let path = dir.join("shortcuts.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "undo = [").unwrap();
        assert!(save_at(&path, &ShortcutMap::default()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "undo = [");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A hand-edited file keeps everything the user wrote through a save made
    /// here: comments, their spelling of a combo, a line naming an action
    /// this build doesn't have, and a line that doesn't parse. Only the
    /// binding changed here is rewritten.
    #[test]
    fn a_save_edits_the_file_in_place() {
        let old = "# my keys\n\
                   undo = \"ctrl+z\"  # lower case is fine\n\
                   future_tool = \"Q\"\n\
                   redo = \"Ctrl+Nope\"\n\
                   tool_pencil = \"Q\"\n";
        let mut map = parse(old).unwrap();
        assert_eq!(map.get(Action::Undo), Some(KeyCombo::ctrl(egui::Key::Z)));
        assert_eq!(
            map.unread,
            [("future_tool".to_string(), "Q".to_string()), ("redo".to_string(), "Ctrl+Nope".to_string())]
        );
        // The bad line's action keeps its default meanwhile.
        assert_eq!(map.get(Action::Redo), ShortcutMap::default().get(Action::Redo));
        map.set(Action::ToolPencil, KeyCombo::plain(egui::Key::P));
        let new = save_text(old, &map).unwrap();
        assert!(new.starts_with("# my keys\nundo = \"ctrl+z\"  # lower case is fine\n"), "{new}");
        assert!(new.contains("future_tool = \"Q\"") && new.contains("redo = \"Ctrl+Nope\""), "{new}");
        assert!(new.contains("tool_pencil = \"P\""), "{new}");
        assert_eq!(parse(&new).unwrap(), map);
        // Binding the bad line's action here replaces the line.
        map.set(Action::Redo, KeyCombo::ctrl(egui::Key::Y));
        let fixed = save_text(&new, &map).unwrap();
        assert!(fixed.contains("redo = \"Ctrl+Y\"") && !fixed.contains("Nope"), "{fixed}");
        // A reset drops what has no default, and keeps names that aren't ours.
        let mut bound = map.clone();
        bound.set(Action::HoldScrub, KeyCombo::plain(egui::Key::N));
        let with = save_text(&fixed, &bound).unwrap();
        assert!(with.contains("hold_scrub"));
        let reset = save_text(&with, &ShortcutMap::default()).unwrap();
        assert!(!reset.contains("hold_scrub") && reset.contains("future_tool"), "{reset}");
    }

    #[test]
    fn key_names_read_in_any_case() {
        assert_eq!(parse_combo("ctrl+space"), Some(KeyCombo::ctrl(egui::Key::Space)));
        assert_eq!(parse_combo("delete"), Some(KeyCombo::plain(egui::Key::Delete)));
        assert_eq!(parse_combo("Shift+esc"), Some(KeyCombo::shift(egui::Key::Escape)));
        assert_eq!(parse_combo("Ctrl++"), Some(KeyCombo::ctrl(egui::Key::Plus)));
        assert_eq!(parse_combo("ctrl+nope"), None);
    }

    /// Ctrl+V for paste_image in a file saved since selections came in is the
    /// user's choice: the old migration only moves it in older files.
    #[test]
    fn paste_on_ctrl_v_is_kept_in_a_current_file() {
        let old = load_from_str("paste_image = \"Ctrl+V\"\n");
        assert_eq!(old.get(Action::PasteImage), Some(KeyCombo::ctrl_shift(egui::Key::V)));
        let current = load_from_str("paste_image = \"Ctrl+V\"\nselection_paste = \"Ctrl+Shift+P\"\n");
        assert_eq!(current.get(Action::PasteImage), Some(KeyCombo::ctrl(egui::Key::V)));
    }

    /// The selection's bindings must not collide with anything else's — a
    /// shared press fires both actions, and a shared held combo makes a
    /// selection drag also pan or zoom.
    #[test]
    fn selection_defaults_clash_with_nothing() {
        let map = ShortcutMap::default();
        let ours = [
            Action::SelectAll,
            Action::SelectInvert,
            Action::SelectionFill,
            Action::SelModeAdd,
            Action::SelModeSubtract,
            Action::SelModeIntersect,
        ];
        for a in ours {
            let c = map.get(a).expect("bound");
            for (&b, &other) in &map.bindings {
                if b != a && shared_on_purpose(a, b).is_none() {
                    assert_ne!(c, other, "{a:?} and {b:?} share {}", c.display());
                }
            }
        }
    }

    #[test]
    fn next_grid_is_alt_g_and_clashes_with_nothing() {
        let map = ShortcutMap::default();
        let c = map.get(Action::PerspectiveNextGrid).expect("bound");
        assert_eq!(c, KeyCombo::alt(egui::Key::G));
        for (&b, &other) in &map.bindings {
            if b != Action::PerspectiveNextGrid {
                assert_ne!(c, other, "shares {} with {b:?}", c.display());
            }
        }
    }

    #[test]
    fn layer_nav_defaults_clash_with_nothing() {
        let map = ShortcutMap::default();
        let ours = Action::ALL.iter().copied().filter(|&a| {
            a.layer_pick().is_some()
                || matches!(
                    a,
                    Action::LayerSelectAbove
                        | Action::LayerSelectBelow
                        | Action::LayerSelectTop
                        | Action::LayerSelectBottom
                        | Action::LayerMoveUp
                        | Action::LayerMoveDown
                )
        });
        let mut n = 0;
        for a in ours {
            n += 1;
            let c = map.get(a).expect("bound");
            for (&b, &other) in &map.bindings {
                if b != a {
                    assert_ne!(c, other, "{a:?} and {b:?} share {}", c.display());
                }
            }
        }
        assert_eq!(n, 15);
        assert_eq!(
            map.get(Action::LayerSelectAbove),
            Some(KeyCombo::alt(egui::Key::W))
        );
        assert_eq!(Action::LayerPick9.layer_pick(), Some(9));
    }

    /// The plain digits are x-sheet keys; Alt+digit must pick a layer
    /// without also inserting a key.
    #[test]
    fn alt_digit_picks_a_layer_and_nothing_else() {
        let map = ShortcutMap::default();
        let ctx = egui::Context::default();
        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        let mut fired = Vec::new();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Num1,
                    physical_key: Some(egui::Key::Num1),
                    pressed: true,
                    repeat: false,
                    modifiers: alt,
                }],
                modifiers: alt,
                ..Default::default()
            },
            |ctx| fired = map.poll_actions(ctx),
        );
        assert_eq!(fired, vec![Action::LayerPick1]);
    }

    /// No two defaults may share a combo, so a fresh install opens Settings
    /// with nothing flagged. Delete is shared on purpose and only noted.
    #[test]
    fn pie_wedges_round_trip_and_a_bad_line_keeps_the_default() {
        use crate::input::pie::PieId;
        let mut map = ShortcutMap::default();
        map.set_wedge(PieId::View, 0, Some(Action::Undo));
        map.set_wedge(PieId::View, 1, None);
        let text = toml::to_string(&map).unwrap();
        assert!(text.contains("pie_view_wedges = \"undo, -,"), "{text}");
        assert_eq!(parse(&text).unwrap(), map);

        // Saved in place: only the changed line moves, comments stay.
        let old = "# mine\nundo = \"Ctrl+Z\"\n";
        let saved = save_text(old, &map).unwrap();
        assert!(saved.starts_with("# mine\n"), "{saved}");
        assert_eq!(parse(&saved).unwrap(), map);

        let bad = "pie_view_wedges = \"undo, not_an_action, -, -, -, -, -, -\"\n";
        let read = parse(bad).unwrap();
        assert_eq!(read.pie(PieId::View), PieId::View.defaults());
        assert_eq!(read.unread.len(), 1);
        // And saving leaves that line as written, for the user to fix.
        assert!(save_text(bad, &read).unwrap().contains("not_an_action"));
    }

    #[test]
    fn custom_pies_and_names_save_and_go_again() {
        use crate::input::pie::{PieId, CUSTOM_PIES};
        let mut map = ShortcutMap::default();
        assert!(map.custom_pies().is_empty());
        let p = map.add_pie([None; 8], Some("  Inking  ")).unwrap();
        assert_eq!(p, PieId::Custom(0));
        map.set_wedge(p, 0, Some(Action::Undo));
        map.set(p.action(), KeyCombo::plain(egui::Key::N));
        map.set_pie_name(PieId::Tools, "My tools");
        assert_eq!(map.pie_name(p), "Inking");
        assert_eq!(map.action_label(p.action()), "Pie: Inking");
        let text = toml::to_string(&map).unwrap();
        assert!(text.contains("pie_custom_1_wedges") && text.contains("pie_custom_1_name = \"Inking\""), "{text}");
        assert!(text.contains("pie_tools_name = \"My tools\""), "{text}");
        assert_eq!(parse(&text).unwrap(), map);

        // Removing it takes every line of it out of the file.
        let saved = save_text(&text, &map).unwrap();
        map.remove_pie(p);
        let after = save_text(&saved, &map).unwrap();
        assert!(!after.contains("custom_1"), "{after}");
        assert_eq!(map.get(p.action()), None);
        assert!(!map.pie_exists(p));
        map.set_wedge(p, 0, Some(Action::Undo));
        assert!(!map.pie_exists(p), "a wedge set doesn't bring it back");

        // An empty name, or its own, is no name; Reset takes a name away too.
        map.set_pie_name(PieId::View, "   ");
        assert_eq!(map.pie_name(PieId::View), "View");
        map.reset_pie(PieId::Tools);
        assert_eq!(map.pie_name(PieId::Tools), "Tools");

        for _ in 0..CUSTOM_PIES {
            assert!(map.add_pie([None; 8], None).is_some());
        }
        assert_eq!(map.add_pie([None; 8], None), None, "all slots taken");
    }

    /// Onion on/off is found where the onion's other actions are, in Keys
    /// and in a wedge's picker, under the same "Onion:" name.
    #[test]
    fn onion_on_off_sits_with_the_other_onion_actions() {
        let i = Action::ALL.iter().position(|&a| a == Action::OnionToggle).unwrap();
        assert_eq!(Action::ALL[i + 1], Action::OnionByKeysToggle);
        assert_eq!(Action::OnionToggle.group(), Action::OnionByKeysToggle.group());
        assert!(Action::OnionToggle.label().starts_with("Onion:"));
    }

    #[test]
    fn removed_built_in_pies_save_as_one_line_and_come_back_as_they_came() {
        use crate::input::pie::PieId;
        let mut map = ShortcutMap::default();
        map.set_wedge(PieId::Tools, 0, Some(Action::Undo));
        map.set_pie_name(PieId::Tools, "Mine");
        map.set(Action::PieTools, KeyCombo::plain(egui::Key::P));
        let text = toml::to_string(&map).unwrap();
        assert!(map.remove_pie(PieId::Tools));
        assert!(map.remove_pie(PieId::Sizes), "a pie that fills itself goes too");
        assert!(!map.remove_pie(PieId::Sizes), "already gone");
        let saved = save_text(&text, &map).unwrap();
        assert!(saved.contains("pies_removed = \"tools, sizes\""), "{saved}");
        assert!(!saved.contains("pie_tools"), "its wedges, name and key lines go: {saved}");
        assert_eq!(parse(&saved).unwrap(), map);
        assert!(!map.pie_exists(PieId::Tools));
        assert_eq!(map.removed_pies(), vec![PieId::Tools, PieId::Sizes]);
        map.set_wedge(PieId::Tools, 0, Some(Action::Undo));
        assert!(!map.pie_exists(PieId::Tools), "a wedge set doesn't bring it back");

        // Back as it came; the line goes once none is left removed.
        map.add_back_pie(PieId::Tools);
        assert_eq!(map.pie(PieId::Tools), PieId::Tools.defaults());
        assert_eq!(map.pie_name(PieId::Tools), "Tools");
        assert_eq!(map.get(Action::PieTools), None, "the key is the user's to set again");
        map.add_back_pie(PieId::Sizes);
        let back = save_text(&saved, &map).unwrap();
        assert!(!back.contains("pies_removed"), "{back}");
        assert_eq!(parse(&back).unwrap(), map);

        // A hand-written line keeps only the built-in pies it names.
        let read = parse("pies_removed = \"view, nope, custom_1,\"").unwrap();
        assert_eq!(read.removed_pies(), vec![PieId::View]);
        assert!(!read.pies.contains_key(&PieId::View));
    }

    #[test]
    fn a_wedge_set_twice_in_one_pie_moves_rather_than_repeats() {
        use crate::input::pie::PieId;
        let mut map = ShortcutMap::default();
        map.set_wedge(PieId::Tools, 0, Some(Action::ToolEraser));
        let w = map.pie(PieId::Tools);
        assert_eq!(w[0], Some(Action::ToolEraser));
        assert_eq!(w[4], None, "the eraser left S");
        map.reset_pie(PieId::Tools);
        assert_eq!(map.pie(PieId::Tools), PieId::Tools.defaults());
        // The two that fill themselves can't be set.
        map.set_wedge(PieId::Sizes, 0, Some(Action::Undo));
        assert_eq!(map.pie(PieId::Sizes), [None; 8]);
    }

    #[test]
    fn the_held_group_is_exactly_the_hold_actions() {
        for &a in Action::ALL {
            assert_eq!(a.group() == KeyGroup::Held, a.is_hold(), "{a:?}");
        }
        // Every group but none has something to list.
        for g in KeyGroup::ALL {
            assert!(Action::ALL.iter().any(|a| a.group() == g), "{g:?} is empty");
        }
    }

    #[test]
    fn search_matches_name_group_and_combo_ignoring_case_and_spaces() {
        let undo = Some(KeyCombo::ctrl(egui::Key::Z));
        assert!(search_matches(Action::Undo, Action::Undo.label(), undo, ""));
        assert!(search_matches(Action::Undo, Action::Undo.label(), undo, "  "));
        assert!(search_matches(Action::Undo, Action::Undo.label(), undo, "UNDO"));
        assert!(search_matches(Action::Undo, Action::Undo.label(), undo, "ctrl + z"));
        assert!(search_matches(Action::Undo, Action::Undo.label(), undo, "edit and"), "its group");
        assert!(!search_matches(Action::Undo, Action::Undo.label(), undo, "shift+z"));
        assert!(!search_matches(Action::Undo, Action::Undo.label(), None, "ctrl+z"), "unbound has no combo");
        let g = Some(KeyCombo::shift_alt(egui::Key::G));
        assert!(search_matches(Action::TogglePerspectiveGrid, Action::TogglePerspectiveGrid.label(), g, "Shift+Alt+G"));
        assert!(!search_matches(Action::TogglePerspectiveGrid, Action::TogglePerspectiveGrid.label(), g, "Shift+G"));
    }

    #[test]
    fn defaults_have_no_conflicts() {
        for (a, clashes) in ShortcutMap::default().clashes() {
            for c in clashes {
                assert!(matches!(c, Clash::Shared(..)), "{a:?} clashes: {c:?}");
            }
        }
    }

    #[test]
    fn the_mid_drag_keys_share_the_press_holds_on_purpose() {
        let map = ShortcutMap::default();
        assert_eq!(map.get(Action::ShapeMove), Some(KeyCombo::plain(egui::Key::Space)));
        assert_eq!(map.get(Action::ShapeCentre), Some(KeyCombo::modifier_only(false, false, true)));
        let c = map.clashes();
        assert!(matches!(c[&Action::ShapeMove][..], [Clash::Shared(Action::PlayPause, _)]));
        assert!(matches!(c[&Action::ShapeCentre][..], [Clash::Shared(Action::CanvasRotate, _)]));
        assert_eq!(map.mid_drag_keys(), vec![egui::Key::Space]);
        // Never a press: Space still plays, and only through PlayPause.
        assert!(Action::ShapeMove.is_hold() && Action::ShapeMove.hold_drag().is_none());

        // On each other, or on Shift, they are a real conflict.
        let mut map = map;
        map.set(Action::ShapeCentre, KeyCombo::plain(egui::Key::Space));
        assert!(map.clashes()[&Action::ShapeMove].contains(&Clash::Action(Action::ShapeCentre)));
        map.set(Action::ShapeCentre, KeyCombo::modifier_only(false, true, false));
        assert!(map.clashes()[&Action::ShapeCentre].iter().any(|c| matches!(c, Clash::Builtin(_))));
    }

    #[test]
    fn clashes_name_the_other_action_and_note_the_delete_pair() {
        let mut map = ShortcutMap::default();
        let clean = map.conflict_count();
        assert_eq!(clean, 0, "{:?}", map.clashes());

        // A press combo taken twice: both rows name each other.
        map.set(Action::ToolInk, KeyCombo::plain(egui::Key::Q));
        let c = map.clashes();
        assert_eq!(c[&Action::ToolInk], vec![Clash::Action(Action::ToolPencil)]);
        assert_eq!(c[&Action::ToolPencil], vec![Clash::Action(Action::ToolInk)]);
        // The Delete pair is a note on both rows, never a conflict.
        assert!(matches!(
            c[&Action::TrackClear][..],
            [Clash::Shared(Action::SelectionDelete, _)]
        ));
        assert!(matches!(
            c[&Action::SelectionDelete][..],
            [Clash::Shared(Action::TrackClear, _)]
        ));
        assert_eq!(map.conflict_count(), 2);

        // Two drag gestures on the same held modifiers.
        map.set(Action::SelModeAdd, KeyCombo::modifier_only(false, true, false));
        assert_eq!(
            map.clashes()[&Action::CanvasPan],
            vec![Clash::Action(Action::SelModeAdd)]
        );
    }

    #[test]
    fn keys_read_outside_the_map_are_flagged() {
        let mut map = ShortcutMap::default();
        map.bindings.clear();
        map.set(Action::FramePrev, KeyCombo::alt(egui::Key::ArrowLeft));
        map.set(Action::OnionToggle, KeyCombo::ctrl_shift(egui::Key::Z));
        map.set(Action::PlayPause, KeyCombo::plain(egui::Key::Tab));
        map.set(Action::Redo, KeyCombo::ctrl_shift(egui::Key::Z));
        map.set(Action::TogglePanels, KeyCombo::ctrl(egui::Key::Tab));
        map.set(Action::FadeOthersToggle, KeyCombo::plain(egui::Key::Backtick));
        let c = map.clashes();
        assert!(matches!(c[&Action::FramePrev][..], [Clash::Builtin(_)]));
        // Tab and ` reach whatever is bound on them, focus or not.
        assert!(!c.contains_key(&Action::PlayPause));
        // Redo's alias: a clash for the other action, and the two share the
        // combo besides.
        assert!(c[&Action::OnionToggle].contains(&Clash::Action(Action::Redo)));
        assert!(c[&Action::OnionToggle].iter().any(|x| matches!(x, Clash::Builtin(_))));
        assert_eq!(c[&Action::Redo], vec![Clash::Action(Action::OnionToggle)]);
        assert!(!c.contains_key(&Action::TogglePanels));
        assert!(!c.contains_key(&Action::FadeOthersToggle));
    }

    /// The reported map: the panels on M, the mini timeline on Shift+M and
    /// the last layer on Tab. Settings flagged Tab, because it was read as
    /// the panel toggle whenever a field had focus, whatever the map said.
    /// The checker backdrop is gone: a file that binds its toggle still
    /// reads, the binding dropped, with no line left over to warn about.
    #[test]
    fn a_saved_checker_toggle_is_dropped_quietly() {
        let map = load_from_str("toggle_checker_bg = \"Ctrl+B\"\nplay_pause = \"Ctrl+Space\"");
        assert_eq!(map.get(Action::ToggleCheckerBg), None);
        assert!(map.unread.is_empty(), "{:?}", map.unread);
        assert_eq!(map.get(Action::PlayPause), Some(KeyCombo::ctrl(egui::Key::Space)));
        assert!(!Action::ALL.contains(&Action::ToggleCheckerBg), "not offered in Settings");
    }

    #[test]
    fn tab_and_backtick_are_free_to_bind() {
        let mut map = ShortcutMap::default();
        map.set(Action::TogglePanels, KeyCombo::plain(egui::Key::M));
        map.set(Action::ToggleMiniTimeline, KeyCombo::shift(egui::Key::M));
        map.set(Action::LayerLast, KeyCombo::plain(egui::Key::Tab));
        map.set(Action::OnionToggle, KeyCombo::plain(egui::Key::Backtick));
        map.set(Action::FadeOthersToggle, KeyCombo::ctrl(egui::Key::Backtick));
        let c = map.clashes();
        for a in [
            Action::TogglePanels,
            Action::ToggleMiniTimeline,
            Action::LayerLast,
            Action::OnionToggle,
            Action::FadeOthersToggle,
        ] {
            assert!(!c.contains_key(&a), "{a:?}: {:?}", c.get(&a));
        }
    }

    /// What `poll` returns for one frame with `key` pressed under `mods`.
    fn press(
        key: egui::Key,
        mods: egui::Modifiers,
        poll: impl FnOnce(&egui::Context) -> Vec<Action>,
    ) -> Vec<Action> {
        let ctx = egui::Context::default();
        let mut fired = Vec::new();
        let mut poll = Some(poll);
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers: mods,
                }],
                modifiers: mods,
                ..Default::default()
            },
            |ctx| {
                if let Some(p) = poll.take() {
                    fired = p(ctx);
                }
            },
        );
        fired
    }

    #[test]
    fn poll_focused_sees_only_the_pass_keys_exactly() {
        let mut map = ShortcutMap::default();
        map.set(Action::TogglePanels, KeyCombo::plain(egui::Key::M));
        map.set(Action::ToggleMiniTimeline, KeyCombo::shift(egui::Key::M));
        map.set(Action::LayerLast, KeyCombo::plain(egui::Key::Tab));
        map.set(Action::OnionToggle, KeyCombo::plain(egui::Key::Backtick));
        let none = egui::Modifiers::default();
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            press(egui::Key::Tab, none, |c| map.poll_focused(c)),
            vec![Action::LayerLast]
        );
        assert!(press(egui::Key::Tab, shift, |c| map.poll_focused(c)).is_empty());
        assert!(press(egui::Key::M, none, |c| map.poll_focused(c)).is_empty());
        assert_eq!(
            press(egui::Key::Backtick, none, |c| map.poll_focused(c)),
            vec![Action::OnionToggle]
        );
        // With nothing focused, M is the panels as usual.
        assert_eq!(
            press(egui::Key::M, none, |c| map.poll_actions(c)),
            vec![Action::TogglePanels]
        );
    }

    /// Run one frame of `events` with `mods` held on `ctx`, and read the input.
    fn with_input<R>(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        mods: egui::Modifiers,
        f: impl FnOnce(&egui::InputState) -> R,
    ) -> R {
        let mut f = Some(f);
        let mut out = None;
        let _ = ctx.run(
            egui::RawInput {
                events,
                modifiers: mods,
                ..Default::default()
            },
            |ctx| {
                if let Some(f) = f.take() {
                    out = Some(ctx.input(f));
                }
            },
        );
        out.unwrap()
    }

    fn key(key: egui::Key, pressed: bool, repeat: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat,
            modifiers,
        }
    }

    const NONE: egui::Modifiers = egui::Modifiers::NONE;
    const CTRL: egui::Modifiers = egui::Modifiers {
        alt: false,
        ctrl: true,
        shift: false,
        mac_cmd: false,
        command: true,
    };
    const SHIFT: egui::Modifiers = egui::Modifiers {
        alt: false,
        ctrl: false,
        shift: true,
        mac_cmd: false,
        command: false,
    };

    #[test]
    fn an_unbound_binding_survives_a_save_over_its_default() {
        let mut map = ShortcutMap::default();
        map.clear(Action::ToolInk);
        let text = toml::to_string_pretty(&map).unwrap();
        assert!(text.contains("tool_ink = \"\""), "{text}");
        let back = load_from_str(&text);
        assert_eq!(back.get(Action::ToolInk), None);
        assert_eq!(back.get(Action::ToolPencil), Some(KeyCombo::plain(egui::Key::Q)));
        // Binding it again makes it ordinary.
        let mut back = back;
        back.set(Action::ToolInk, KeyCombo::plain(egui::Key::W));
        let again = load_from_str(&toml::to_string_pretty(&back).unwrap());
        assert_eq!(again.get(Action::ToolInk), Some(KeyCombo::plain(egui::Key::W)));
    }

    /// Files written before holds could be keys: the gestures keep their
    /// bare modifiers, and the new holds come up unbound.
    #[test]
    fn old_shortcut_files_still_load() {
        let map = load_from_str(
            r#"
            play_pause = "Ctrl+Space"
            layer_last = "Tab"
            toggle_panels = "M"
            canvas_zoom = "Ctrl"
            canvas_pan = "Shift"
            canvas_rotate = "Alt"
            sel_mode_intersect = "Shift+Alt"
            "#,
        );
        assert_eq!(map.get(Action::CanvasZoom), Some(KeyCombo::modifier_only(true, false, false)));
        assert_eq!(map.get(Action::CanvasPan), Some(KeyCombo::modifier_only(false, true, false)));
        assert_eq!(map.get(Action::PlayPause), Some(KeyCombo::ctrl(egui::Key::Space)));
        for a in [Action::HoldToolAdjust, Action::HoldScrub, Action::HoldFlip, Action::HoldSwatchPie] {
            assert_eq!(map.get(a), None, "{a:?} starts unbound");
        }
    }

    /// A fresh install groups on Ctrl+G and finds the perspective grid on
    /// Shift+Alt+G; a file from before keeps its grid on Ctrl+G and gets
    /// grouping unbound, rather than a clash.
    #[test]
    fn ctrl_g_groups_unless_an_old_file_has_the_grid_there() {
        let map = ShortcutMap::default();
        assert_eq!(map.get(Action::LayerGroup), Some(KeyCombo::ctrl(egui::Key::G)));
        assert_eq!(map.get(Action::TogglePerspectiveGrid), Some(KeyCombo::shift_alt(egui::Key::G)));
        assert_eq!(map.get(Action::LayerUngroup), None);
        let old = load_from_str("toggle_perspective_grid = \"Ctrl+G\"\ntool_pencil = \"Q\"\n");
        assert_eq!(old.get(Action::TogglePerspectiveGrid), Some(KeyCombo::ctrl(egui::Key::G)));
        assert_eq!(old.get(Action::LayerGroup), None);
        assert_eq!(old.conflict_count(), map.conflict_count(), "no new clash");
        // Saved and loaded again, it stays that way.
        let again = load_from_str(&toml::to_string_pretty(&old).unwrap());
        assert_eq!(again.get(Action::LayerGroup), None);
        // A file that already says what grouping is keeps it.
        let set = load_from_str("toggle_perspective_grid = \"Ctrl+G\"\nlayer_group = \"Ctrl+Shift+G\"\n");
        assert_eq!(set.get(Action::LayerGroup), Some(KeyCombo::ctrl_shift(egui::Key::G)));
    }

    #[test]
    fn a_bad_entry_drops_only_itself() {
        let map = load_from_str(
            r#"
            tool_pencil = "P"
            tool_ink = "Ctrl+NotAKey"
            an_action_from_the_future = "Q"
            "#,
        );
        assert_eq!(map.get(Action::ToolPencil), Some(KeyCombo::plain(egui::Key::P)));
        assert_eq!(map.get(Action::ToolInk), Some(KeyCombo::plain(egui::Key::W)), "default kept");
    }

    #[test]
    fn a_key_hold_matches_only_while_down_with_exact_modifiers() {
        let ctx = egui::Context::default();
        let space = KeyCombo::plain(egui::Key::Space);
        let ctrl_space = KeyCombo::ctrl(egui::Key::Space);
        let read = |i: &egui::InputState| {
            (space.held(i), ctrl_space.held(i), space.still_held(i))
        };
        assert_eq!(with_input(&ctx, vec![], NONE, read), (false, false, false));
        let down = vec![key(egui::Key::Space, true, false, NONE)];
        assert_eq!(with_input(&ctx, down, NONE, read), (true, false, true));
        // Still down a frame later, with no new event.
        assert_eq!(with_input(&ctx, vec![], NONE, read), (true, false, true));
        // Ctrl on top: exactly Ctrl+Space now, and Space is still held.
        assert_eq!(with_input(&ctx, vec![], CTRL, read), (false, true, true));
        let up = vec![key(egui::Key::Space, false, false, NONE)];
        assert_eq!(with_input(&ctx, up, NONE, read), (false, false, false));
        // A bare-modifier hold needs exactly its modifiers.
        let shift = KeyCombo::modifier_only(false, true, false);
        assert!(with_input(&ctx, vec![], SHIFT, |i| shift.held(i)));
        assert!(!with_input(&ctx, vec![], NONE, |i| shift.held(i)));
    }

    #[test]
    fn hold_actions_never_fire_as_presses() {
        let mut map = ShortcutMap::default();
        map.bindings.clear();
        map.set(Action::HoldScrub, KeyCombo::plain(egui::Key::J));
        map.set(Action::CanvasPan, KeyCombo::plain(egui::Key::H));
        assert!(press(egui::Key::J, NONE, |c| map.poll_actions(c)).is_empty());
        assert!(press(egui::Key::H, NONE, |c| map.poll_actions(c)).is_empty());
    }

    /// Space held to pan, then Ctrl pressed: Space's auto-repeat now arrives
    /// as Ctrl+Space, which must not play and pause on every repeat.
    #[test]
    fn holding_a_hold_key_does_not_repeat_presses_on_it() {
        let mut map = ShortcutMap::default();
        map.set(Action::CanvasPan, KeyCombo::plain(egui::Key::Space));
        map.set(Action::PlayPause, KeyCombo::ctrl(egui::Key::Space));
        let ctx = egui::Context::default();
        // egui marks a repeat itself, from whether the key was already down.
        let poll = |ctx: &egui::Context, events, mods| {
            let mut fired = Vec::new();
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    modifiers: mods,
                    ..Default::default()
                },
                |ctx| fired = map.poll_actions(ctx),
            );
            fired
        };
        let space = |pressed, mods| key(egui::Key::Space, pressed, false, mods);
        assert!(poll(&ctx, vec![space(true, NONE)], NONE).is_empty(), "Space down: a hold");
        assert!(poll(&ctx, vec![space(true, CTRL)], CTRL).is_empty(), "its repeat under Ctrl");
        assert!(poll(&ctx, vec![space(false, CTRL)], CTRL).is_empty());
        assert_eq!(poll(&ctx, vec![space(true, CTRL)], CTRL), vec![Action::PlayPause]);
        // A key no hold uses still repeats as it always has.
        map.set(Action::FrameNext, KeyCombo::plain(egui::Key::S));
        let mut fired = Vec::new();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![key(egui::Key::S, true, true, NONE)],
                ..Default::default()
            },
            |ctx| fired = map.poll_actions(ctx),
        );
        assert_eq!(fired, vec![Action::FrameNext]);
    }

    #[test]
    fn the_more_specific_hold_wins() {
        let mut map = ShortcutMap::default();
        map.set(Action::CanvasZoom, KeyCombo::modifier_only(true, false, false));
        map.set(Action::HoldScrub, KeyCombo::ctrl(egui::Key::Space));
        let ctx = egui::Context::default();
        let held = |ctx: &egui::Context, events, mods| {
            with_input(ctx, events, mods, |i| map.held_drag(i).map(|(a, _)| a))
        };
        assert_eq!(held(&ctx, vec![], CTRL), Some(Action::CanvasZoom));
        let down = vec![key(egui::Key::Space, true, false, CTRL)];
        assert_eq!(held(&ctx, down, CTRL), Some(Action::HoldScrub));
        assert_eq!(held(&ctx, vec![], NONE), None, "Space alone is bound to nothing");
    }

    #[test]
    fn hold_and_press_on_one_combo_clash() {
        let mut map = ShortcutMap::default();
        // Moving a shape mid-drag shares Space on purpose; not this pair.
        map.clear(Action::ShapeMove);
        map.set(Action::CanvasPan, KeyCombo::plain(egui::Key::Space));
        map.set(Action::PlayPause, KeyCombo::plain(egui::Key::Space));
        let c = map.clashes();
        assert!(c[&Action::CanvasPan].contains(&Clash::Action(Action::PlayPause)));
        assert!(c[&Action::PlayPause].contains(&Clash::Action(Action::CanvasPan)));
        // Different modifiers: the repeat rule keeps them apart.
        map.set(Action::PlayPause, KeyCombo::ctrl(egui::Key::Space));
        let c = map.clashes();
        assert!(!c.contains_key(&Action::CanvasPan) && !c.contains_key(&Action::PlayPause));
    }

    #[test]
    fn capturing_shift_alone_binds_it_on_release() {
        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        let shift_alt = egui::Modifiers {
            alt: true,
            shift: true,
            ..Default::default()
        };
        let mut c = HoldCapture::default();
        assert_eq!(c.step(NONE, None), None, "arms");
        assert_eq!(c.step(SHIFT, None), None);
        assert_eq!(c.step(NONE, None), Some(KeyCombo::modifier_only(false, true, false)));
        // Two at once, let go one at a time: the peak is what was held.
        let mut c = HoldCapture::default();
        c.step(NONE, None);
        assert_eq!(c.step(SHIFT, None), None);
        assert_eq!(c.step(shift_alt, None), None);
        assert_eq!(c.step(alt, None), None);
        assert_eq!(c.step(NONE, None), Some(KeyCombo::modifier_only(false, true, true)));
        // Ctrl already down when capture began isn't taken for the binding.
        let mut c = HoldCapture::default();
        assert_eq!(c.step(CTRL, None), None);
        assert_eq!(c.step(NONE, None), None);
        assert_eq!(c.step(NONE, None), None);
        // A key goes in with whatever is held.
        assert_eq!(c.step(CTRL, Some(egui::Key::Space)), Some(KeyCombo::ctrl(egui::Key::Space)));
    }

    #[test]
    fn selection_modes_are_holds_and_never_fire_as_presses() {
        let map = ShortcutMap::default();
        for a in [Action::SelModeAdd, Action::SelModeSubtract, Action::SelModeIntersect] {
            assert!(a.is_hold());
            assert!(map.get(a).is_some_and(|c| c.key.is_none()));
        }
        assert!(!Action::SelectAll.is_hold());
    }

    /// Shift+Backspace fills; it must not also clear the drawing it just
    /// filled, which a loose modifier match would do.
    #[test]
    fn fill_selection_does_not_also_clear() {
        let map = ShortcutMap::default();
        let ctx = egui::Context::default();
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let mut fired = Vec::new();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Backspace,
                    physical_key: Some(egui::Key::Backspace),
                    pressed: true,
                    repeat: false,
                    modifiers: shift,
                }],
                modifiers: shift,
                ..Default::default()
            },
            |ctx| fired = map.poll_actions(ctx),
        );
        assert_eq!(fired, vec![Action::SelectionFill]);
    }

    fn mods(ctrl: bool, shift: bool, alt: bool) -> egui::Modifiers {
        egui::Modifiers {
            ctrl,
            command: ctrl,
            shift,
            alt,
            ..Default::default()
        }
    }

    /// Out of the box: frames, Shift for drawings, Ctrl zooms, Alt pans the
    /// tracks. Two modifiers do nothing.
    #[test]
    fn the_wheel_defaults_and_its_modifiers() {
        let map = ShortcutMap::default();
        assert_eq!(map.wheel_action(mods(false, false, false)), WheelAction::Frames);
        assert_eq!(map.wheel_action(mods(false, true, false)), WheelAction::Drawings);
        assert_eq!(map.wheel_action(mods(true, false, false)), WheelAction::Zoom);
        assert_eq!(map.wheel_action(mods(false, false, true)), WheelAction::PanTimeline);
        assert_eq!(map.wheel_action(mods(true, true, false)), WheelAction::Nothing);
        assert_eq!(map.wheel_slot_of(WheelAction::Zoom), Some(WheelSlot::Ctrl));
        assert_eq!(map.wheel_slot_of(WheelAction::Layers), None);
    }

    /// The wheel lines read in any case, `none` empties a slot, and a slot
    /// the file doesn't name keeps its default.
    #[test]
    fn wheel_lines_read_from_the_file() {
        let map = parse("shift_wheel = \"Zoom\"\nctrl_wheel = \"none\"\nalt_wheel = \"brush_size\"\n").unwrap();
        assert_eq!(map.wheel[&WheelSlot::Shift], WheelAction::Zoom);
        assert_eq!(map.wheel[&WheelSlot::Ctrl], WheelAction::Nothing);
        assert_eq!(map.wheel[&WheelSlot::Alt], WheelAction::BrushSize);
        assert_eq!(map.wheel[&WheelSlot::Plain], WheelAction::Frames, "the default");
        assert!(map.unread.is_empty());
    }

    /// A wheel line that doesn't read costs that slot only: its default
    /// stands in, and the line stays as written through a save until the
    /// slot is set here.
    #[test]
    fn a_bad_wheel_line_is_kept_as_written() {
        let old = "# wheel\nshift_wheel = \"sideways\"\nundo = \"Ctrl+Z\"\n";
        let mut map = parse(old).unwrap();
        assert_eq!(map.unread, [("shift_wheel".to_string(), "sideways".to_string())]);
        assert_eq!(map.wheel[&WheelSlot::Shift], WheelAction::Drawings, "default meanwhile");
        let new = save_text(old, &map).unwrap();
        assert!(new.contains("shift_wheel = \"sideways\""), "{new}");
        map.set_wheel(WheelSlot::Shift, WheelAction::Layers);
        assert!(map.unread.is_empty());
        let fixed = save_text(&new, &map).unwrap();
        assert!(fixed.contains("shift_wheel = \"layers\"") && !fixed.contains("sideways"), "{fixed}");
    }

    /// A save writes the wheel lines into the file in place: comments and
    /// the user's own spelling stay, and a changed slot is rewritten.
    #[test]
    fn a_save_writes_the_wheel_in_place() {
        let old = "# my wheel\nwheel = \"FRAMES\"  # notches\n";
        let mut map = parse(old).unwrap();
        let new = save_text(old, &map).unwrap();
        assert!(new.starts_with("# my wheel\nwheel = \"FRAMES\"  # notches\n"), "{new}");
        assert!(new.contains("shift_wheel = \"drawings\""), "{new}");
        assert_eq!(parse(&new).unwrap(), map);
        map.set_wheel(WheelSlot::Plain, WheelAction::Drawings);
        let changed = save_text(&new, &map).unwrap();
        assert!(changed.starts_with("# my wheel\nwheel = \"drawings\""), "{changed}");
        assert!(!changed.contains("FRAMES"), "{changed}");
        assert_eq!(parse(&changed).unwrap(), map);
        // A fresh file carries them as well.
        let fresh = toml::to_string_pretty(&map).unwrap();
        assert_eq!(parse(&fresh).unwrap(), map);
        assert!(fresh.contains("alt_wheel = \"pan_timeline\""), "{fresh}");
    }
}
