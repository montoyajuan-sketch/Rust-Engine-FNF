#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ControlInputFrame {
    pub lane_pressed: [bool; 4],
    pub lane_held: [bool; 4],
    pub space_pressed: bool,
    pub space_held: bool,
    pub shift_pressed: bool,
    pub shift_held: bool,
    /// Dedicated Freeplay touch actions; never interpreted as gameplay lanes.
    pub menu_action_a_pressed: bool,
    pub menu_action_b_pressed: bool,
    pub menu_action_c_pressed: bool,
    pub menu_action_d_pressed: bool,
    /// Dedicated touch pause action, separate from the editable gameplay pad.
    pub pause_pressed: bool,
    /// Resolved, user-rebindable Psych UI actions (keyboard or gamepad).
    pub ui_up_pressed: bool,
    pub ui_down_pressed: bool,
    pub ui_up_held: bool,
    pub ui_down_held: bool,
    pub ui_left_pressed: bool,
    pub ui_right_pressed: bool,
    pub accept_pressed: bool,
    pub back_pressed: bool,
    pub reset_pressed: bool,
    pub ui_left_held: bool,
    pub ui_right_held: bool,
}
