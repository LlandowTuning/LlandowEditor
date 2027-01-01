//! "Export list as CSV": the project list as it is shown.
use crate::browser::Browser;

impl Browser {
    /// The listed projects as CSV text: the tab, search, filters and sort as
    /// they are, with every column whether it shows or not, and a column for
    /// each own field the user defined or a listed project holds.
    pub(in crate::browser) fn list_csv(&mut self) -> String {
        self.rows();
        let own = self.own_keys(Vec::new(), self.rows.iter().filter_map(|&i| self.index.entries.get(i)));
        le_core::csv_text::project_list_with(&self.index.entries, &self.rows, &own)
    }

    pub(in crate::browser) fn export_list(&mut self) {
        let text = self.list_csv();
        self.problem = crate::csv_file::save_as("Export project list", "projects.csv".into(), &text).err();
    }
}
