# frozen_string_literal: true

# Fixed tokens, so tests can tell callers apart
class TokenIdentifier < ActionMCP::GatewayIdentifier
  User = Data.define(:id)
  TOKENS = { "alice-token" => User.new(id: "alice"), "bob-token" => User.new(id: "bob") }.freeze

  identifier :user
  authenticates :bearer_token

  def resolve
    token = @request.headers["Authorization"].to_s[/\ABearer (.+)\z/, 1]
    TOKENS.fetch(token) { raise Unauthorized, "Unknown token" }
  end
end
