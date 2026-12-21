# Replies and threads

```rust
let question = team.send(&alice, "Lunch?").await?;
let answer = team.send(&bob, OutgoingMessage::text("Yes").reply_to(question.id)).await?;

question.reply_count().await?;                                        // 1
let counts = Message::reply_counts(&ids).await?;                       // a whole page in one query
let thread = team.replies_for(&alice, question.id, MessagePage::latest(25)).await?; // newest first
let previews = team.reply_previews(&alice, &page).await?;              // what each reply answers
```

A reply carries `reply_to_id` and stays in the main timeline too, so clients can show it as a quote (WhatsApp style) or hide replies and open a thread (Slack style). A reply must be to a message in the same conversation that the sender can see and that wasn't unsent. Reply counts leave out unsent replies. A preview is only given for a message the viewer can see, so a reply doesn't leak history from before someone joined.
