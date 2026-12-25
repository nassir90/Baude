use super::*;

impl Record {
    pub(super) fn late_host_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = std::path::PathBuf::from(std::env::var("RECORD_DATA").unwrap());
        assert!(dir.join(".late-host-fixture").is_file());
        let listing = |picture: bool| hosted::Listing {
            books: vec![Notebook::new("Original")],
            rows: hosted::tree(&[], &[hosted::BotSession {
                id: "forecast".into(), name: "Forecast".into(), parent: None, picture: Some("1".into()),
            }]),
            pictures: if picture {
                vec![("forecast".into(), "1".into(), include_bytes!("../../../packaging/icons/baude-512@2x.png").to_vec())]
            } else {
                vec![]
            },
        };
        self.reading = true;
        self.pick_host("Studio".into(), window, cx);
        let stamp = self.hosted.stamp();
        self.took_host(listing(true), stamp);
        let (old, had) = self.drawer.request();
        assert_eq!(had.len(), 1);
        self.pick_host("Garden".into(), window, cx);
        self.pick_host("Studio".into(), window, cx);
        self.host_listed("Studio", old, stamp, Ok(listing(false)), cx);
        assert!(!self.read_once && self.drawer.rows.is_empty() && self.drawer.faces.is_empty());
        let (fresh, had) = self.drawer.request();
        assert!(had.is_empty());
        self.host_listed("Studio", fresh, self.hosted.stamp(), Ok(listing(true)), cx);
        assert!(self.read_once && self.drawer.rows.len() == 1 && self.drawer.faces.len() == 1);
        eprintln!("Late host check passed");
    }
}
