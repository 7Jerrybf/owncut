//! 多選狀態：媒體庫素材與時間軸片段共用。

use eframe::egui::Modifiers;

#[derive(Clone, Debug)]
pub struct Selection<T> {
    /// 依選取順序排列，最後一個是主要項目（屬性面板顯示它）。
    items: Vec<T>,
    /// Shift 範圍選取的起點。
    anchor: Option<T>,
}

impl<T> Default for Selection<T> {
    fn default() -> Self {
        Self { items: Vec::new(), anchor: None }
    }
}

impl<T: Clone + PartialEq> Selection<T> {
    pub fn primary(&self) -> Option<T> {
        self.items.last().cloned()
    }

    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn contains(&self, item: &T) -> bool {
        self.items.contains(item)
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.anchor = None;
    }

    /// 只選這一個。
    pub fn set(&mut self, item: T) {
        self.items = vec![item.clone()];
        self.anchor = Some(item);
    }

    /// 換成一組項目。
    pub fn replace(&mut self, items: Vec<T>) {
        self.anchor = items.last().cloned();
        self.items = items;
    }

    /// 併入尚未選取的項目，不改變主要項目與範圍起點。
    pub fn include(&mut self, items: Vec<T>) {
        let missing: Vec<T> = items.into_iter().filter(|i| !self.contains(i)).collect();
        self.items.splice(0..0, missing);
    }

    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        self.items.retain(|i| keep(i));
        if self.anchor.as_ref().is_some_and(|a| !keep(a)) {
            self.anchor = None;
        }
    }

    /// 點擊：Ctrl 加入／移出、Shift 選取範圍（加按 Ctrl 則併入現有選取）、否則單選。
    /// `range` 回傳起點到終點之間（含兩端）的所有項目。
    pub fn click(&mut self, item: T, modifiers: Modifiers, range: impl FnOnce(&T, &T) -> Vec<T>) {
        if modifiers.shift {
            let Some(anchor) = self.anchor.clone().or_else(|| self.primary()) else {
                return self.set(item);
            };
            if !modifiers.command {
                self.items.clear();
            }
            for i in range(&anchor, &item) {
                if i != item && !self.items.contains(&i) {
                    self.items.push(i);
                }
            }
            self.items.retain(|i| *i != item);
            self.items.push(item);
            self.anchor = Some(anchor);
        } else if modifiers.command {
            if self.contains(&item) {
                self.items.retain(|i| *i != item);
            } else {
                self.items.push(item.clone());
            }
            self.anchor = Some(item);
        } else {
            self.set(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(a: &u32, b: &u32) -> Vec<u32> {
        (*a.min(b)..=*a.max(b)).collect()
    }

    #[test]
    fn ctrl_toggles_and_shift_selects_ranges() {
        let mut s = Selection::default();
        s.click(2, Modifiers::NONE, range);
        s.click(5, Modifiers::COMMAND, range);
        assert_eq!(s.items(), [2, 5]);
        s.click(5, Modifiers::COMMAND, range);
        assert_eq!(s.items(), [2]);
        s.click(2, Modifiers::NONE, range);
        s.click(4, Modifiers::SHIFT, range);
        assert_eq!(s.items(), [2, 3, 4]);
        // 起點不變，範圍可以反向縮放。
        s.click(1, Modifiers::SHIFT, range);
        assert_eq!(s.items(), [2, 1]);
        s.click(7, Modifiers::COMMAND, range);
        s.click(9, Modifiers::SHIFT | Modifiers::COMMAND, range);
        assert_eq!(s.items(), [2, 1, 7, 8, 9]);
        assert_eq!(s.primary(), Some(9));
    }
}
