# frozen_string_literal: true

class AnonymousIdentifier < ActionMCP::GatewayIdentifier
  identifier :user
  authenticates :none

  def resolve
    TokenIdentifier::User.new(id: "anonymous")
  end
end
