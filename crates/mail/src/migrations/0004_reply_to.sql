-- Where an answer goes when the sender asked (mailing lists): Outlook's replyTo.
ALTER TABLE messages ADD COLUMN reply_to_list TEXT NOT NULL DEFAULT '';
