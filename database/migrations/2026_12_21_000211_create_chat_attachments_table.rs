use laravel::db::Transaction;

use crate::tables::{self, prefixed};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tables::migrate(tx, file!(), async |tx| {
        tx.schema()
            .create(prefixed!("attachments"), |table| {
                table.id();
                table
                    .foreign_id("message_id")
                    .references(prefixed!("messages"))
                    .cascade_on_delete();
                // The storage disk and the path on it. The file is deleted from
                // the disk when its message is unsent.
                table.string("disk");
                table.string("path");
                // The file name the sender's device gave, for showing and saving.
                table.string("name");
                table.string("mime_type").length(100).nullable();
                table.big_integer("size");
                // Whether the file's contents are a JPEG, PNG, GIF or WebP image.
                table.boolean("is_image").default(false);
                table.timestamps();

                table.index(["message_id"]).name(prefixed!("attachments_message_id_index"));
            })
            .await
    })
    .await
}
