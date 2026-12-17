# frozen_string_literal: true

class NoteTemplate < ActionMCP::ResourceTemplate
  description "A note, by id"
  uri_template "notes://{id}"
  mime_type "text/plain"

  parameter :id, description: "Note id", required: true

  def self.list(session: nil)
    [ build_resource(uri: "notes://1", name: "Note 1") ]
  end

  def resolve
    ActionMCP::Content::Resource.new("notes://#{id}", "text/plain", text: "Note #{id} for #{ActionMCP::Current.user&.id || 'anyone'}")
  end
end
