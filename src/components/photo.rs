use leptos::prelude::*;

/// A photo placed near the top-center of the page that the visitor can drag
/// around. Dragging is attached once the node is mounted in the browser.
#[component]
pub fn DraggablePhoto(
    /// Image source path (served from the `public/assets` dir).
    #[prop(into)]
    src: String,
    /// Accessible alt text.
    #[prop(into)]
    alt: String,
) -> impl IntoView {
    let node_ref = NodeRef::<leptos::html::Img>::new();

    // After hydration, make the photo draggable (`hydrate` build only).
    #[cfg(feature = "hydrate")]
    {
        use leptos::wasm_bindgen::JsCast;
        node_ref.on_load(move |el| {
            let element: web_sys::HtmlElement = el.unchecked_into();
            crate::flow::drag::make_draggable(&element);
        });
    }

    view! {
        <div class="photo-wrap">
            <img
                node_ref=node_ref
                class="profile-photo"
                src=src
                alt=alt
                draggable="false"
            />
        </div>
    }
}
