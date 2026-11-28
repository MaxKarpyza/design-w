//! The attachment row of the agent panel: the attach button and a chip's remove button are named
//! for a screen reader, and a chip shows the file's name, type and size.

use egui::accesskit::Node;
use figcraft_agent::attachments::{Attachment, AttachmentKind};
use figcraft_engine::Session;

use crate::layers_drag_tests::Ui;

fn nodes(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, node)| node).collect()
}

#[test]
fn the_attach_button_and_a_chip_have_screen_reader_names() {
    let mut u = Ui::new(Session::new());
    u.app.agent.open = true;
    u.app
        .agent
        .test_attach(Attachment::from_bytes("Photo.png", AttachmentKind::Image("image/png"), vec![1, 2, 3], true).expect("an image attachment"));
    let nodes = nodes(&mut u);
    assert!(
        nodes.iter().any(|n| n.role() == egui::accesskit::Role::Button && n.label() == Some("Add files to the prompt")),
        "the attach button is named"
    );
    assert!(
        nodes.iter().any(|n| n.value().is_some_and(|v| v.contains("Photo.png") && v.contains("PNG image"))),
        "the chip names the file and its type"
    );
    assert!(nodes.iter().any(|n| n.role() == egui::accesskit::Role::Button && n.label() == Some("Remove Photo.png")), "the remove button is named");
}
