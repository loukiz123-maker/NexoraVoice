use crate::model::Project;

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub label: String,
    pub project: Project,
    pub selected_layer_id: Option<String>,
}

/// История отмены и повтора действий с ограниченной глубиной и отслеживанием несохранённых изменений.
#[derive(Debug, Clone)]
pub struct History {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    max_depth: usize,
    revision: u64,
    saved_revision: u64,
    /// Отложенный снимок перед началом непрерывного жеста (перетаскивание, ползунок).
    pending_gesture: Option<HistoryEntry>,
}

impl Default for History {
    fn default() -> Self {
        Self::new(60)
    }
}

impl History {
    pub fn new(max_depth: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_depth: max_depth.max(5),
            revision: 0,
            saved_revision: 0,
            pending_gesture: None,
        }
    }

    pub fn reset(&mut self, mark_clean: bool) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.pending_gesture = None;
        self.revision = 0;
        self.saved_revision = if mark_clean { 0 } else { u64::MAX };
    }

    /// Записывает состояние **до** дискретного изменения проекта.
    pub fn push_before_change(
        &mut self,
        label: impl Into<String>,
        project: &Project,
        selected_layer_id: Option<String>,
    ) {
        self.pending_gesture = None;
        self.push_entry(HistoryEntry {
            label: label.into(),
            project: project.clone(),
            selected_layer_id,
        });
        self.redo_stack.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Начинает непрерывное изменение (например, перетаскивание слоя или ползунок яркости).
    /// Сохраняет снимок «до» только один раз на весь жест.
    pub fn begin_gesture(
        &mut self,
        label: impl Into<String>,
        project: &Project,
        selected_layer_id: Option<String>,
    ) {
        if self.pending_gesture.is_none() {
            self.pending_gesture = Some(HistoryEntry {
                label: label.into(),
                project: project.clone(),
                selected_layer_id,
            });
        }
    }

    /// Завершает непрерывный жест: если проект действительно изменился, добавляет одну запись в историю.
    pub fn commit_gesture(&mut self, current_project: &Project) -> bool {
        let Some(entry) = self.pending_gesture.take() else {
            return false;
        };
        if entry.project == *current_project {
            return false;
        }
        self.push_entry(entry);
        self.redo_stack.clear();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub fn cancel_gesture(&mut self) {
        self.pending_gesture = None;
    }

    pub fn has_pending_gesture(&self) -> bool {
        self.pending_gesture.is_some()
    }

    /// Выполняет отмену (Ctrl+Z). Возвращает `Some(выбранный_слой)`, если отмена состоялась.
    pub fn undo(
        &mut self,
        current_project: &mut Project,
        current_selected: Option<String>,
    ) -> Option<Option<String>> {
        if let Some(pending) = self.pending_gesture.take() {
            if pending.project != *current_project {
                self.push_entry(pending);
                self.redo_stack.clear();
                self.revision = self.revision.wrapping_add(1);
            }
        }
        let prev = self.undo_stack.pop()?;
        let redo_entry = HistoryEntry {
            label: prev.label.clone(),
            project: current_project.clone(),
            selected_layer_id: current_selected,
        };
        self.redo_stack.push(redo_entry);
        *current_project = prev.project;
        self.revision = self.revision.wrapping_sub(1);
        Some(prev.selected_layer_id)
    }

    /// Выполняет повтор (Ctrl+Y / Ctrl+Shift+Z).
    pub fn redo(
        &mut self,
        current_project: &mut Project,
        current_selected: Option<String>,
    ) -> Option<Option<String>> {
        self.pending_gesture = None;
        let next = self.redo_stack.pop()?;
        let undo_entry = HistoryEntry {
            label: next.label.clone(),
            project: current_project.clone(),
            selected_layer_id: current_selected,
        };
        self.undo_stack.push(undo_entry);
        *current_project = next.project;
        self.revision = self.revision.wrapping_add(1);
        Some(next.selected_layer_id)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(|e| e.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo_stack.last().map(|e| e.label.as_str())
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
    }

    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    fn push_entry(&mut self, entry: HistoryEntry) {
        if self.undo_stack.len() >= self.max_depth {
            self.undo_stack.remove(0);
            // Если сохранённая ревизия выпала из истории, отмечаем её недостижимой,
            // чтобы после отмены статус "не сохранено" не исчез ошибочно.
            if self.saved_revision < self.revision.saturating_sub(self.max_depth as u64) {
                self.saved_revision = u64::MAX;
            }
        }
        self.undo_stack.push(entry);
    }
}
