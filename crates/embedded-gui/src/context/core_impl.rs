use crate::{
    geometry::{DirtyTracker, Rect},
    haptics::{HapticPattern, HapticSequencer},
    input::UiEvent,
    present::PresentRegion,
    render::RenderQuality,
    style::{Style, Theme, VisualState, WidgetStyle, lerp_style},
    widget::{MenuContract, StyleClassId, WidgetId},
    widgets::WidgetNode,
};
use heapless::Vec;

use super::*;

impl<'a, const NODES: usize, const EVENTS: usize, const DIRTY: usize>
    GuiContext<'a, NODES, EVENTS, DIRTY>
{
    pub fn new(viewport: Rect) -> Self {
        let mut dirty = DirtyTracker::new();
        let _ = dirty.mark_all(viewport);
        Self {
            viewport,
            widgets: Vec::new(),
            subscriptions: Vec::new(),
            dispatch_policies: Vec::new(),
            class_styles: Vec::new(),
            styles: None,
            style_len: 0,
            events: Vec::new(),
            dirty,
            theme: Theme::default(),
            focus: None,
            active_focus_group: None,
            render_quality: RenderQuality::High,
            long_press_ms: 500,
            textarea_cursor_blink_ms: 500,
            textarea_cursor_blink_elapsed_ms: 0,
            press_repeat_delay_ms: 650,
            press_repeat_interval_ms: 140,
            select_double_window_ms: 300,
            select_elapsed_ms: 0,
            last_select_id: None,
            pointer_double_window_ms: 300,
            pointer_elapsed_ms: 0,
            last_pointer_id: None,
            pressed: None,
            inertia_scroll: None,
            scroll_spring_back: None,
            scroll_physics: ScrollPhysics::default(),
            state_transition_ms: 0,
            state_transitions: Vec::new(),
            widget_press_timings: Vec::new(),
            widget_key_policies: Vec::new(),
            widget_key_bindings: Vec::new(),
            menu_contract: MenuContract::default(),
            #[cfg(feature = "textarea")]
            textarea_undo: Vec::new(),
            #[cfg(feature = "textarea")]
            textarea_redo: Vec::new(),
            haptic_sequencer: HapticSequencer::new(),
            translation_table: None,
            active_language: crate::i18n::LanguageId::EN,
            theme_transition_from: None,
            theme_transition_to: None,
            theme_transition_duration_ms: 0,
            theme_transition_elapsed_ms: 0,
            next_id: 1,
        }
    }

    /// Creates a context that copies runtime styles into `styles`.
    ///
    /// A context created with [`GuiContext::new`] has no arena: static and themed
    /// styles work, and a call that needs an owned style returns
    /// [`GuiError::StylesFull`].
    pub fn new_with_styles(viewport: Rect, styles: &'a mut [WidgetStyle]) -> Self {
        let mut ctx = Self::new(viewport);
        ctx.styles = Some(styles);
        ctx
    }

    /// Copies `style` into the arena and returns its entry.
    pub(crate) fn intern_owned(&mut self, style: WidgetStyle) -> Result<u16, GuiError> {
        let len = self.style_len as usize;
        let Some(slot) = self.styles.as_mut().and_then(|arena| arena.get_mut(len)) else {
            return Err(GuiError::StylesFull);
        };
        *slot = style;
        self.style_len = self.style_len.saturating_add(1);
        Ok(len as u16)
    }

    /// Applies a builder's style input.
    pub(crate) fn intern_style(
        &mut self,
        input: crate::style::StyleInput,
    ) -> Result<crate::style::StyleRef, GuiError> {
        use crate::style::{StyleInput, StyleRef};
        Ok(match input {
            StyleInput::Static(style) => StyleRef::Static(style),
            StyleInput::Themed => StyleRef::Themed,
            StyleInput::Ref(style) => style,
            StyleInput::Owned(style) => StyleRef::Owned(self.intern_owned(style)?),
        })
    }

    pub(crate) fn style_at(&self, index: u16) -> Option<&WidgetStyle> {
        self.styles.as_ref()?.get(index as usize)
    }

    pub(crate) fn style_at_mut(&mut self, index: u16) -> Option<&mut WidgetStyle> {
        self.styles.as_mut()?.get_mut(index as usize)
    }

    /// Resolves a style reference that does not belong to a node.
    pub(crate) fn resolve_ref(&self, style: crate::style::StyleRef) -> WidgetStyle {
        match style {
            crate::style::StyleRef::Static(style) => *style,
            crate::style::StyleRef::Themed => crate::style::DEFAULT_STYLE,
            crate::style::StyleRef::Owned(index) => self
                .style_at(index)
                .copied()
                .unwrap_or(crate::style::DEFAULT_STYLE),
        }
    }

    /// Resolves a node's style for rendering.
    pub(crate) fn resolved_style(&self, node: &WidgetNode<'a>) -> WidgetStyle {
        match node.style {
            crate::style::StyleRef::Themed => self.theme.widget_style_for_kind(&node.kind),
            style => self.resolve_ref(style),
        }
    }

    /// Gives `id` a slot in the arena, copying its current style in.
    pub(crate) fn promote_style(&mut self, id: WidgetId) -> Result<u16, GuiError> {
        let current = {
            let node = self.node(id).ok_or(GuiError::NotFound)?;
            if let crate::style::StyleRef::Owned(index) = node.style {
                return Ok(index);
            }
            self.resolved_style(node)
        };
        let index = self.intern_owned(current)?;
        if let Some(node) = self.node_mut(id) {
            node.style = crate::style::StyleRef::Owned(index);
        }
        Ok(index)
    }

    pub const fn viewport(&self) -> Rect {
        self.viewport
    }

    pub fn set_viewport(&mut self, viewport: Rect) -> Result<(), GuiError> {
        self.viewport = viewport;
        self.dirty.mark_all(viewport)?;
        Ok(())
    }

    pub fn clear_widgets(&mut self) -> Result<(), GuiError> {
        self.widgets.clear();
        self.subscriptions.clear();
        self.dispatch_policies.clear();
        self.class_styles.clear();
        self.focus = None;
        self.pressed = None;
        self.inertia_scroll = None;
        self.scroll_spring_back = None;
        self.last_select_id = None;
        self.select_elapsed_ms = 0;
        self.last_pointer_id = None;
        self.pointer_elapsed_ms = 0;
        self.state_transitions.clear();
        self.widget_press_timings.clear();
        self.widget_key_policies.clear();
        self.widget_key_bindings.clear();
        #[cfg(feature = "textarea")]
        self.textarea_undo.clear();
        #[cfg(feature = "textarea")]
        self.textarea_redo.clear();
        self.dirty.mark_all(self.viewport)?;
        Ok(())
    }

    pub const fn long_press_threshold_ms(&self) -> u32 {
        self.long_press_ms
    }

    pub fn set_long_press_threshold_ms(&mut self, threshold_ms: u32) {
        self.long_press_ms = threshold_ms.max(1);
    }

    pub fn set_press_repeat_timing(&mut self, delay_ms: u32, interval_ms: u32) {
        self.press_repeat_delay_ms = delay_ms.max(1);
        self.press_repeat_interval_ms = interval_ms.max(1);
    }

    pub fn set_double_select_window_ms(&mut self, window_ms: u32) {
        self.select_double_window_ms = window_ms.max(1);
    }

    pub fn set_double_pointer_window_ms(&mut self, window_ms: u32) {
        self.pointer_double_window_ms = window_ms.max(1);
    }

    pub fn menu_contract(&self) -> MenuContract {
        self.menu_contract
    }

    pub fn set_menu_contract(&mut self, contract: MenuContract) {
        self.menu_contract = contract;
    }

    pub fn set_widget_press_timing(
        &mut self,
        id: WidgetId,
        timing: PressTiming,
    ) -> Result<(), GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        let timing = PressTiming {
            long_press_ms: timing.long_press_ms.max(1),
            repeat_delay_ms: timing.repeat_delay_ms.max(1),
            repeat_interval_ms: timing.repeat_interval_ms.max(1),
        };
        if let Some((_, current)) = self
            .widget_press_timings
            .iter_mut()
            .find(|(timing_id, _)| *timing_id == id)
        {
            *current = timing;
            return Ok(());
        }
        self.widget_press_timings
            .push((id, timing))
            .map_err(|_| GuiError::WidgetsFull)
    }

    pub fn clear_widget_press_timing(&mut self, id: WidgetId) -> Result<(), GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        if let Some(pos) = self
            .widget_press_timings
            .iter()
            .position(|(timing_id, _)| *timing_id == id)
        {
            self.widget_press_timings.remove(pos);
        }
        Ok(())
    }

    pub fn widget_press_timing(&self, id: WidgetId) -> Result<Option<PressTiming>, GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        Ok(self
            .widget_press_timings
            .iter()
            .find(|(timing_id, _)| *timing_id == id)
            .map(|(_, timing)| *timing))
    }

    pub fn set_widget_key_input_policy(
        &mut self,
        id: WidgetId,
        policy: WidgetKeyInputPolicy,
    ) -> Result<(), GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        if let Some((_, current)) = self
            .widget_key_policies
            .iter_mut()
            .find(|(policy_id, _)| *policy_id == id)
        {
            *current = policy;
            return Ok(());
        }
        self.widget_key_policies
            .push((id, policy))
            .map_err(|_| GuiError::WidgetsFull)
    }

    pub fn clear_widget_key_input_policy(&mut self, id: WidgetId) -> Result<(), GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        if let Some(pos) = self
            .widget_key_policies
            .iter()
            .position(|(policy_id, _)| *policy_id == id)
        {
            self.widget_key_policies.remove(pos);
        }
        Ok(())
    }

    pub fn widget_key_input_policy(
        &self,
        id: WidgetId,
    ) -> Result<Option<WidgetKeyInputPolicy>, GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        Ok(self
            .widget_key_policies
            .iter()
            .find(|(policy_id, _)| *policy_id == id)
            .map(|(_, policy)| *policy))
    }

    pub fn set_widget_key_bindings(
        &mut self,
        id: WidgetId,
        bindings: WidgetKeyBindings,
    ) -> Result<(), GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        if let Some((_, current)) = self
            .widget_key_bindings
            .iter_mut()
            .find(|(binding_id, _)| *binding_id == id)
        {
            *current = bindings;
            return Ok(());
        }
        self.widget_key_bindings
            .push((id, bindings))
            .map_err(|_| GuiError::WidgetsFull)
    }

    pub fn clear_widget_key_bindings(&mut self, id: WidgetId) -> Result<(), GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        if let Some(pos) = self
            .widget_key_bindings
            .iter()
            .position(|(binding_id, _)| *binding_id == id)
        {
            self.widget_key_bindings.remove(pos);
        }
        Ok(())
    }

    pub fn widget_key_bindings(&self, id: WidgetId) -> Result<Option<WidgetKeyBindings>, GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        Ok(self
            .widget_key_bindings
            .iter()
            .find(|(binding_id, _)| *binding_id == id)
            .map(|(_, bindings)| *bindings))
    }

    pub fn set_scroll_physics(
        &mut self,
        velocity_threshold: f32,
        velocity_decay: f32,
        drag_velocity_blend: f32,
    ) {
        self.scroll_physics.velocity_threshold = velocity_threshold.max(0.001);
        self.scroll_physics.velocity_decay = velocity_decay.clamp(0.01, 0.999);
        self.scroll_physics.drag_velocity_blend = drag_velocity_blend.clamp(0.01, 1.0);
    }

    /// Enables/disables iOS/Flutter-style rubber-band overscroll (see
    /// [`ScrollPhysics::rubber_band`]). Defaults to `false`.
    pub fn set_scroll_rubber_band(&mut self, enabled: bool) {
        self.scroll_physics.rubber_band = enabled;
    }

    pub fn set_state_transition_duration_ms(&mut self, duration_ms: u32) {
        self.state_transition_ms = duration_ms;
        if duration_ms == 0 {
            self.state_transitions.clear();
        }
    }

    pub fn active_state_transitions(&self) -> usize {
        self.state_transitions.len()
    }

    pub fn set_textarea_cursor_blink_timing(&mut self, period_ms: u32) {
        self.textarea_cursor_blink_ms = period_ms.max(1);
    }

    pub fn widgets(&self) -> &[WidgetNode<'a>] {
        self.widgets.as_slice()
    }

    pub fn dirty_regions(&self) -> &[Rect] {
        self.dirty.as_slice()
    }

    /// Returns `true` if at least one dirty region is pending render/present.
    pub fn has_dirty(&self) -> bool {
        !self.dirty.as_slice().is_empty()
    }

    pub fn present_regions(&self) -> impl Iterator<Item = PresentRegion> + '_ {
        self.dirty
            .as_slice()
            .iter()
            .copied()
            .map(PresentRegion::from)
    }

    pub fn bounding_present_region(&self) -> Option<PresentRegion> {
        self.dirty.bounding_rect().map(PresentRegion::from)
    }

    pub fn clear_dirty(&mut self) {
        self.dirty.clear();
    }

    /// Returns current capacity utilization and telemetry statistics across fixed buffers.
    pub fn capacity_stats(&self) -> crate::context::types::CapacityStats {
        crate::context::types::CapacityStats {
            nodes_used: self.widgets.len(),
            nodes_capacity: NODES,
            events_used: self.events.len(),
            events_capacity: EVENTS,
            dirty_used: self.dirty.len(),
            dirty_capacity: DIRTY,
            subscriptions_used: self.subscriptions.len(),
        }
    }

    pub const fn theme(&self) -> Theme {
        self.theme
    }

    pub fn set_theme(&mut self, theme: Theme) -> Result<(), GuiError> {
        self.theme = theme;
        {
            let Self {
                widgets,
                styles,
                theme,
                ..
            } = self;
            let mut arena = styles.as_deref_mut();
            for node in widgets.iter_mut() {
                if node.style_class.is_some() {
                    continue;
                }
                match node.style {
                    crate::style::StyleRef::Owned(index) => {
                        if let Some(slot) = arena.as_mut().and_then(|a| a.get_mut(index as usize)) {
                            *slot = theme.widget_style_for_kind(&node.kind);
                        }
                    }
                    _ => node.style = crate::style::StyleRef::Themed,
                }
            }
        }
        self.dirty.mark_all(self.viewport)?;
        Ok(())
    }

    pub fn set_widget_style(&mut self, id: WidgetId, style: WidgetStyle) -> Result<(), GuiError> {
        self.node(id).ok_or(GuiError::NotFound)?;
        let index = match self.node(id).map(|node| node.style) {
            Some(crate::style::StyleRef::Owned(index)) => {
                let slot = self.style_at_mut(index).ok_or(GuiError::StylesFull)?;
                *slot = style;
                index
            }
            _ => self.intern_owned(style)?,
        };
        let node = self.node_mut(id).ok_or(GuiError::NotFound)?;
        node.style = crate::style::StyleRef::Owned(index);
        self.mark_subtree_dirty(id)
    }

    /// Points `id` at a style in flash.
    pub fn set_widget_style_static(
        &mut self,
        id: WidgetId,
        style: &'static WidgetStyle,
    ) -> Result<(), GuiError> {
        let node = self.node_mut(id).ok_or(GuiError::NotFound)?;
        node.style = crate::style::StyleRef::Static(style);
        self.mark_subtree_dirty(id)
    }

    pub fn set_translation_table(&mut self, table: &'a crate::i18n::TranslationTable<'a>) {
        self.translation_table = Some(table);
    }

    pub fn translation_table(&self) -> Option<&'a crate::i18n::TranslationTable<'a>> {
        self.translation_table
    }

    pub const fn active_language(&self) -> crate::i18n::LanguageId {
        self.active_language
    }

    pub fn set_language(&mut self, lang: crate::i18n::LanguageId) -> Result<(), GuiError> {
        self.active_language = lang;
        self.dirty.mark_all(self.viewport)?;
        Ok(())
    }

    pub fn translate(&self, key: &'a str) -> &'a str {
        if let Some(table) = self.translation_table {
            table.translate_lang(key, self.active_language)
        } else {
            key
        }
    }

    /// Looks up a localized string by numeric/enum MessageId using the active language in O(1) time.
    pub fn translate_id(&self, id: crate::i18n::MessageId) -> Option<&'a str> {
        self.translation_table
            .and_then(|table| table.translate_id_lang(id, self.active_language))
    }

    /// Formats a localized string template for the active language by interpolating arguments into a stack buffer.
    pub fn translate_fmt<'b, const CAP: usize>(
        &self,
        key: &'a str,
        args: &[&str],
        buf: &'b mut heapless::String<CAP>,
    ) -> Result<&'b str, GuiError> {
        if let Some(table) = self.translation_table {
            table
                .translate_fmt_lang(key, self.active_language, args, buf)
                .map_err(|_| GuiError::Formatting)
        } else {
            buf.clear();
            crate::i18n::interpolate_template(key, args, buf).map_err(|_| GuiError::Formatting)?;
            Ok(buf.as_str())
        }
    }

    /// Binds a widget to a reactive signal, registering the widget as a subscriber.
    pub fn bind_signal<T: Copy + PartialEq, const S: usize>(
        &mut self,
        widget_id: WidgetId,
        signal: &mut crate::state::Signal<T, S>,
    ) -> Result<(), GuiError> {
        if self.node(widget_id).is_none() {
            return Err(GuiError::NotFound);
        }
        if !signal.subscribe(widget_id) {
            return Err(GuiError::WidgetsFull);
        }
        Ok(())
    }

    /// Checks a signal for dirty state. If mutated, automatically invalidates dirty rectangles
    /// for all subscribed widgets and clears the signal's dirty flag.
    pub fn poll_signal<T: Copy + PartialEq, const S: usize>(
        &mut self,
        signal: &mut crate::state::Signal<T, S>,
    ) -> Result<bool, GuiError> {
        if signal.is_dirty() {
            for &sub_id in signal.subscribers() {
                if let Some(rect) = self.absolute_rect(sub_id) {
                    let _ = self.dirty.add(rect);
                }
            }
            signal.clear_dirty();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Syncs a signal value to a widget property and auto-invalidates if changed.
    pub fn sync_signal_property<T: Copy + PartialEq, const S: usize, F>(
        &mut self,
        signal: &mut crate::state::Signal<T, S>,
        widget_id: WidgetId,
        key: crate::widget::PropertyKey,
        map_fn: F,
    ) -> Result<bool, GuiError>
    where
        F: Fn(T) -> crate::widget::PropertyValue<'a>,
    {
        let dirty = self.poll_signal(signal)?;
        if dirty {
            let val = map_fn(signal.get());
            self.set_widget_property(widget_id, key, val)?;
        }
        Ok(dirty)
    }

    pub fn start_theme_transition(
        &mut self,
        target: Theme,
        duration_ms: u32,
    ) -> Result<(), GuiError> {
        if duration_ms == 0 {
            self.set_theme(target)?;
        } else {
            self.theme_transition_from = Some(self.theme);
            self.theme_transition_to = Some(target);
            self.theme_transition_duration_ms = duration_ms;
            self.theme_transition_elapsed_ms = 0;
        }
        Ok(())
    }

    pub fn play_haptic(&mut self, pattern: HapticPattern) {
        self.haptic_sequencer.play(pattern);
    }

    pub fn stop_haptic(&mut self) {
        self.haptic_sequencer.stop();
    }

    pub fn haptic_intensity(&self) -> u8 {
        self.haptic_sequencer.current_intensity()
    }

    pub fn set_style_class(
        &mut self,
        class: StyleClassId,
        style: impl Into<crate::style::StyleInput>,
    ) -> Result<(), GuiError> {
        if class == StyleClassId::NONE {
            return Ok(());
        }
        let style = self.intern_style(style.into())?;
        if let Some((_, slot)) = self.class_styles.iter_mut().find(|(id, _)| *id == class) {
            *slot = style;
        } else {
            self.class_styles
                .push((class, style))
                .map_err(|_| GuiError::WidgetsFull)?;
        }
        self.dirty.mark_all(self.viewport)?;
        Ok(())
    }

    pub fn clear_style_class(&mut self, class: StyleClassId) -> Result<(), GuiError> {
        if let Some(pos) = self.class_styles.iter().position(|(id, _)| *id == class) {
            self.class_styles.remove(pos);
            self.dirty.mark_all(self.viewport)?;
        }
        Ok(())
    }

    pub fn set_style_class_state(
        &mut self,
        class: StyleClassId,
        state: VisualState,
        style: Style,
    ) -> Result<(), GuiError> {
        if class == StyleClassId::NONE {
            return Ok(());
        }
        let index = match self
            .class_styles
            .iter()
            .find(|(id, _)| *id == class)
            .map(|(_, style)| *style)
        {
            Some(crate::style::StyleRef::Owned(index)) => index,
            existing => {
                let base = existing
                    .map(|style| self.resolve_ref(style))
                    .unwrap_or(crate::style::DEFAULT_STYLE);
                let index = self.intern_owned(base)?;
                if let Some((_, slot)) = self.class_styles.iter_mut().find(|(id, _)| *id == class) {
                    *slot = crate::style::StyleRef::Owned(index);
                } else {
                    self.class_styles
                        .push((class, crate::style::StyleRef::Owned(index)))
                        .map_err(|_| GuiError::WidgetsFull)?;
                }
                index
            }
        };
        if let Some(slot) = self.style_at_mut(index) {
            *slot = slot.with_state_override(state, style);
        }
        self.dirty.mark_all(self.viewport)?;
        Ok(())
    }

    pub fn set_widget_style_class(
        &mut self,
        id: WidgetId,
        class: Option<StyleClassId>,
    ) -> Result<(), GuiError> {
        let node = self.node_mut(id).ok_or(GuiError::NotFound)?;
        node.style_class = class.filter(|c| *c != StyleClassId::NONE);
        self.mark_subtree_dirty(id)
    }

    pub fn apply_widget_style_transition(
        &mut self,
        id: WidgetId,
        from: VisualState,
        to: VisualState,
        t: f32,
    ) -> Result<(), GuiError> {
        let index = self.promote_style(id)?;
        let slot = self.style_at_mut(index).ok_or(GuiError::StylesFull)?;
        let blended = lerp_style(slot.resolve(from), slot.resolve(to), t);
        *slot = slot.with_state_override(VisualState::Normal, blended);
        self.mark_subtree_dirty(id)
    }

    pub const fn render_quality(&self) -> RenderQuality {
        self.render_quality
    }

    pub fn set_render_quality(&mut self, quality: RenderQuality) -> Result<(), GuiError> {
        if self.render_quality != quality {
            self.render_quality = quality;
            self.dirty.mark_all(self.viewport)?;
        }
        Ok(())
    }

    pub const fn focus(&self) -> Option<WidgetId> {
        self.focus
    }

    pub fn set_focus(&mut self, focus: Option<WidgetId>) -> Result<(), GuiError> {
        if let Some(id) = focus {
            self.node(id).ok_or(GuiError::NotFound)?;
            if !self.effective_focusable(id) {
                return Err(GuiError::NotFound);
            }
        }

        let old = self.focus;
        self.focus = focus;
        self.textarea_cursor_blink_elapsed_ms = 0;
        self.set_textarea_cursor_visible(old, true);
        self.set_textarea_cursor_visible(focus, true);
        self.start_focus_transitions(old, focus);
        self.mark_focus_pair(old, focus)?;
        if let Some(id) = old {
            self.push_event(UiEvent::Defocused(id))?;
        }
        if let Some(id) = focus {
            self.push_event(UiEvent::Focused(id))?;
        }
        self.push_event(UiEvent::FocusChanged { old, new: focus })?;
        Ok(())
    }
}
